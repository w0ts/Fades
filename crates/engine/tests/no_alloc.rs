use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;

use fades_engine::journal::Capture;
use fades_engine::{
    Assign, Band, ClickSound, Command, DeckCommand, DrumMachine, EDITOR, EffectKind, FxCommand,
    FxMode, Grid, MixerCommand, MixerFx, StemCommand, StemControls, StemMaster, StemMasterSettings,
    Stems, SyncCommand, Track, channel, create_effect, fx_pattern,
};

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

#[test]
fn audio_callback_does_not_allocate() {
    renders_without_allocating(false);
}

/// The same with a set recording capturing: the numbering and the tap on
/// the writers' side, the count and the journal on the audio thread.
#[test]
fn audio_callback_does_not_allocate_while_a_set_is_recorded() {
    renders_without_allocating(true);
}

#[allow(clippy::too_many_lines)]
fn renders_without_allocating(record: bool) {
    let rate = 44_100u32;
    let samples: Vec<f32> = (0..rate * 30)
        .flat_map(|i| [(i as f32 * 0.02).sin(), (i as f32 * 0.03).sin()])
        .collect();
    let stems = Arc::new(Stems(std::array::from_fn(|_| {
        Track::from_stereo(rate, samples.clone())
    })));
    let track = Arc::new(Track::from_stereo(rate, samples));
    let mut mastering = StemMasterSettings::default();
    mastering.compressor.enabled = true;
    mastering.limiter.enabled = true;
    let (mut renderer, mut controller) = channel(rate);
    let mut out = vec![0.0f32; 4 * 256];

    let sound = fx_pattern::Sound {
        name: "kick".into(),
        samples: vec![0.5; 4000].into(),
        rate: 44_100.0,
        level: 1.0,
        patterns: [fx_pattern::Steps {
            bits: 0b0101_0101_0101_0101,
            per_beat: 4,
        }; fx_pattern::PATTERNS],
    };
    let (tap, _feed) = fades_engine::record_tap(rate, 2.0);
    let (key_tap, _key_feed) = fades_engine::record_tap(rate, 2.0);
    let build = |with_loads: bool| {
        let mut commands = Vec::new();
        for deck in 0..2 {
            if with_loads {
                commands.push(Command::Deck(deck, DeckCommand::Load(Arc::clone(&track))));
            }
            let grid = Grid::new(120.0 + deck as f64 * 4.0, 0.0);
            commands.push(Command::Deck(deck, DeckCommand::SetGrid(Some(grid))));
            commands.push(Command::Deck(deck, DeckCommand::Play));
        }
        commands.extend([
            Command::Sync(SyncCommand::SetSync(1, true)),
            Command::Deck(1, DeckCommand::SetKeylock(true)),
            Command::Mixer(MixerCommand::Eq(0, Band::Low, 0.0)),
            Command::Mixer(MixerCommand::Filter(1, -0.6)),
            Command::Mixer(MixerCommand::Assign(0, Assign::A)),
            Command::Mixer(MixerCommand::Crossfader(0.3)),
            Command::Mixer(MixerCommand::Cue(1, true)),
            Command::DeckTick(0, true),
            Command::MasterTick(true),
            Command::Deck(0, DeckCommand::AutoLoop { beats: 4.0 }),
            Command::Sync(SyncCommand::SetMaster(Some(0))),
            Command::Deck(
                1,
                DeckCommand::BeatJump {
                    beats: 8.0,
                    stay_in_loop: true,
                },
            ),
            Command::Mixer(MixerCommand::Filter(1, 0.7)),
            // Cue presses: recorded as where they landed.
            Command::Deck(1, DeckCommand::Hotcue(2)),
            Command::Deck(1, DeckCommand::Hotcue(2)),
            Command::Deck(1, DeckCommand::CueDown),
            Command::Deck(1, DeckCommand::CueUp),
            Command::Deck(1, DeckCommand::CupDown),
            Command::Deck(1, DeckCommand::CupUp),
        ]);
        for (slot, kind) in [EffectKind::Delay, EffectKind::Reverb, EffectKind::LoFi]
            .into_iter()
            .enumerate()
        {
            commands.push(Command::Fx(FxCommand::SetEffect {
                unit: 0,
                slot,
                effects: std::array::from_fn(|_| create_effect(kind, rate)),
            }));
            commands.push(Command::Fx(FxCommand::SetAmount(0, slot, 0.7)));
            commands.push(Command::Fx(FxCommand::SetSlotOn(0, slot, true)));
        }
        commands.extend([
            Command::Fx(FxCommand::SetOn(0, true)),
            Command::Fx(FxCommand::Assign {
                channel: 0,
                unit: 0,
                on: true,
            }),
            Command::Fx(FxCommand::Assign {
                channel: 1,
                unit: 0,
                on: true,
            }),
            Command::Fx(FxCommand::SetMode(1, FxMode::Single)),
            Command::Fx(FxCommand::SetEffect {
                unit: 1,
                slot: 0,
                effects: std::array::from_fn(|_| create_effect(EffectKind::Phaser, rate)),
            }),
            Command::Fx(FxCommand::SetOn(1, true)),
            Command::Fx(FxCommand::Assign {
                channel: 1,
                unit: 1,
                on: true,
            }),
            Command::Fx(FxCommand::SetParam(1, 2, 0.3)),
            // The rebuilt gater as unit 2's single effect, its buttons on.
            Command::Fx(FxCommand::SetEffect {
                unit: 1,
                slot: 0,
                effects: std::array::from_fn(|_| create_effect(EffectKind::SmoothGater, rate)),
            }),
            Command::Fx(FxCommand::SetButton(1, 0, true)),
            Command::Fx(FxCommand::SetButton(1, 1, true)),
            Command::Fx(FxCommand::SetMode(2, FxMode::DrumMachine)),
            Command::Fx(FxCommand::SetKit {
                unit: 2,
                players: std::array::from_fn(|_| {
                    Box::new(DrumMachine::new(std::slice::from_ref(&sound), rate))
                }),
            }),
            Command::Fx(FxCommand::SetOn(2, true)),
            Command::Fx(FxCommand::Assign {
                channel: 0,
                unit: 2,
                on: true,
            }),
            Command::Fx(FxCommand::PatternDuck(2, true)),
            Command::Fx(FxCommand::PatternStep(2, 3, true)),
            Command::Fx(FxCommand::PatternKnob(2, 2, 0.5)),
            Command::Fx(FxCommand::PatternReset(2)),
            Command::Fx(FxCommand::PatternRoll(2, true)),
        ]);
        // The chorus, the reverse delay and the flanger in unit 4's slots.
        for (slot, kind) in [
            EffectKind::Chorus,
            EffectKind::ReverseDelay,
            EffectKind::Flanger,
        ]
        .into_iter()
        .enumerate()
        {
            commands.push(Command::Fx(FxCommand::SetEffect {
                unit: 3,
                slot,
                effects: std::array::from_fn(|_| create_effect(kind, rate)),
            }));
            commands.push(Command::Fx(FxCommand::SetAmount(3, slot, 0.8)));
            commands.push(Command::Fx(FxCommand::SetSlotOn(3, slot, true)));
        }
        commands.extend([
            Command::Fx(FxCommand::SetOn(3, true)),
            Command::Fx(FxCommand::Assign {
                channel: 1,
                unit: 3,
                on: true,
            }),
        ]);
        if with_loads {
            commands.push(Command::Deck(2, DeckCommand::LoadStems(Arc::clone(&stems))));
        }
        commands.extend([
            Command::Stem(
                2,
                StemCommand::Mastering(Some(Box::new(StemMaster::new(
                    &mastering,
                    f64::from(rate),
                )))),
            ),
            Command::Deck(2, DeckCommand::Play),
            Command::Fx(FxCommand::Assign {
                channel: 2,
                unit: 0,
                on: true,
            }),
            Command::Stem(
                2,
                StemCommand::Controls(
                    1,
                    StemControls {
                        fx_send: 0.5,
                        filter: 0.8,
                        ..StemControls::default()
                    },
                ),
            ),
            Command::Deck(2, DeckCommand::SetKeylock(true)),
            // The noise mixer FX on channel B, its knob moved: its level
            // glides.
            Command::Fx(FxCommand::MixerFxSelect(1, Some(MixerFx::Noise))),
            Command::Fx(FxCommand::MixerFxOn(1, true)),
            Command::Fx(FxCommand::MixerFxKnob(1, 0.4)),
            Command::Fx(FxCommand::MixerFxKnob(1, 0.9)),
        ]);
        // The Track Editor's deck, its click on and synced.
        if with_loads {
            commands.push(Command::Deck(EDITOR, DeckCommand::Load(Arc::clone(&track))));
        }
        commands.extend([
            Command::Deck(EDITOR, DeckCommand::SetGrid(Some(Grid::new(126.0, 0.1)))),
            Command::Deck(EDITOR, DeckCommand::Play),
            Command::Sync(SyncCommand::SetSync(EDITOR, true)),
            Command::Mixer(MixerCommand::Cue(EDITOR, true)),
            Command::EditorClick(Some(ClickSound::Hat)),
        ]);
        commands
    };
    for command in build(true) {
        controller.send(command).unwrap();
        for _ in 0..10 {
            renderer.render(&mut out, 4, Some((2, 3)));
        }
    }
    controller.collect_garbage();
    let commands = build(false);
    let mut capture = record.then(|| Capture::start(&controller.command_sender()).unwrap());
    let sent = commands.len();

    let before = allocations();
    controller.send(Command::RecordTap(Some(tap))).unwrap();
    controller.send(Command::KeyTap(Some(key_tap))).unwrap();
    for command in commands {
        controller.send(command).unwrap();
        for _ in 0..20 {
            renderer.render(&mut out, 4, Some((2, 3)));
        }
    }
    assert_eq!(allocations() - before, 0, "the audio callback allocated");
    if let Some(capture) = &mut capture {
        let mut out = Vec::new();
        capture.drain(&mut out);
        assert_eq!(capture.dropped(), 0);
        // Everything but the editor deck's own commands and its click.
        assert_eq!(out.len(), sent - 3);
        let landed = out
            .iter()
            .filter(|s| {
                matches!(
                    s.event,
                    fades_engine::journal::SetEvent::Deck(1, DeckCommand::Landed(_))
                )
            })
            .count();
        assert_eq!(landed, 6, "the cue presses landed");
    }
}

#[test]
fn measuring_the_device_inputs_does_not_allocate() {
    let meters = fades_engine::input_meter::InputMeters::new(8, 48_000);
    let block: Vec<f32> = (0..8 * 512).map(|i| (i as f32 * 0.01).sin()).collect();
    let before = allocations();
    for _ in 0..100 {
        meters.measure(&block);
    }
    assert_eq!(allocations() - before, 0, "the input meters allocated");
    assert!(meters.peak(7) > 0.5);
}

/// The timecode record's signal on inputs 2 and 3 of four: `seconds` of the
/// needle moving at `pitch(t)` cycles per second from `cycle`.
fn timecode_input(seconds: f64, rate: u32, pitch: impl Fn(f64) -> f64) -> Vec<f32> {
    use fades_engine::timecode::Format;
    let generator = fades_timecode::Generator::new(Format::TraktorA, 0, 300_000);
    let mut cycle = 100_000.0;
    (0..(seconds * f64::from(rate)) as usize)
        .flat_map(|n| {
            let (l, r) = generator.frame(cycle);
            cycle += pitch(n as f64 / f64::from(rate)) * 2000.0 / f64::from(rate);
            [0.0, 0.0, l, r]
        })
        .collect()
}

#[test]
fn timecode_decks_do_not_allocate() {
    use fades_engine::timecode::{DeckTimecode, Format, Mode, Table, TimecodeDeck, decoder_config};
    let rate = 44_100u32;
    let block = 256usize;
    let (mut renderer, mut controller) = channel(rate);
    let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(block * 4 * 16);
    renderer.set_input(Some(fades_engine::input::InputFeed::new(consumer, 4, 4096)));
    let table = Arc::new(Table::build(Format::TraktorA));
    let config = decoder_config(Format::TraktorA, rate, false, false);
    let mut upsampled = config;
    upsampled.upsample = fades_timecode::Upsample::Four;
    let samples: Vec<f32> = (0..rate * 30)
        .flat_map(|i| [(i as f32 * 0.02).sin(), (i as f32 * 0.03).sin()])
        .collect();
    let track = Arc::new(Track::from_stereo(rate, samples));
    let deck = |config, mode| {
        let settings = DeckTimecode {
            mode,
            ..DeckTimecode::default()
        };
        TimecodeDeck::for_engine(Arc::clone(&table), config, (2, 3), settings)
    };
    for ch in 0..3 {
        controller
            .send(Command::Deck(ch, DeckCommand::Load(Arc::clone(&track))))
            .unwrap();
        controller
            .send(Command::Deck(ch, DeckCommand::SetKeylock(ch == 1)))
            .unwrap();
    }
    controller
        .send(Command::Timecode(0, Some(deck(config, Mode::Relative))))
        .unwrap();
    controller
        .send(Command::Timecode(1, Some(deck(config, Mode::Absolute))))
        .unwrap();
    controller
        .send(Command::Timecode(2, Some(deck(upsampled, Mode::Relative))))
        .unwrap();
    controller
        .send(Command::Sync(SyncCommand::SetSync(2, true)))
        .unwrap();
    // Play, back, stop, a lifted needle, a needle drop.
    let input = timecode_input(6.0, rate, |t| match t {
        t if t < 2.0 => 1.0,
        t if t < 2.5 => -1.0,
        t if t < 3.0 => 0.0,
        _ => 1.08,
    });
    let mut out = vec![0.0f32; 2 * block];
    let mut render = |producer: &mut rtrb::Producer<f32>, frames: &[f32]| {
        for chunk in frames.chunks(4 * block) {
            for &v in chunk {
                if producer.push(v).is_err() {
                    break;
                }
            }
            renderer.render(&mut out, 2, None);
        }
    };
    let (warm, rest) = input.split_at(4 * rate as usize);
    render(&mut producer, warm);
    controller.collect_garbage();
    let replacement = deck(config, Mode::Relative);
    let silence = vec![0.0f32; 4 * rate as usize / 2];
    // A set recording takes the records' drives meanwhile.
    let mut capture = Capture::start(&controller.command_sender()).unwrap();
    let before = allocations();
    controller
        .send(Command::Timecode(0, Some(replacement)))
        .unwrap();
    controller
        .send(Command::TimecodeSettings(1, DeckTimecode::default()))
        .unwrap();
    render(&mut producer, rest);
    render(&mut producer, &silence);
    render(&mut producer, rest);
    controller.send(Command::Timecode(1, None)).unwrap();
    render(&mut producer, rest);
    assert_eq!(allocations() - before, 0, "a timecode deck allocated");
    assert!(controller.state().timecode[0].is_some());
    let (mut moves, mut drives) = (Vec::new(), Vec::new());
    capture.drain(&mut moves);
    capture.drain_outside(&mut drives);
    assert_eq!(capture.dropped(), 0);
    assert!(drives.len() > 100, "the drives were recorded");
    // A playback replays them in the records' place.
    let (lane, marks) = lane_of(&drives, rate, block);
    controller.send(Command::Lane(Some(lane))).unwrap();
    render(&mut producer, rest);
    controller.collect_garbage();
    let before = allocations();
    render(&mut producer, rest);
    render(&mut producer, rest);
    assert_eq!(allocations() - before, 0, "a replayed record allocated");
    // The User takes the deck and a fader over: the lane leaves the set's
    // moves for them aside, without allocating either.
    take_over(&controller.command_sender(), &marks);
    let before = allocations();
    render(&mut producer, rest);
    render(&mut producer, rest);
    assert_eq!(allocations() - before, 0, "a take allocated");
    assert!(marks.mask().taken(fades_engine::takeover::Key::Fader(1)));
}

/// A gesture on channel 1's fader takes it (the sender marks it), and deck
/// 0 is taken as its record does.
fn take_over(sender: &fades_engine::CommandSender, marks: &fades_engine::LaneMarks) {
    sender.set_takeover(Some(marks.mask()));
    let fader = Command::Mixer(fades_engine::MixerCommand::Fader(1, 0.5));
    let gesture = fades_engine::journal::Origin::Gesture;
    sender.send_from(gesture, fader).unwrap();
    marks.mask().take(fades_engine::takeover::Key::Deck(0));
}

/// A lane replaying `drives` (deck 0's record taken first), three moves a
/// block.
fn lane_of(
    drives: &[fades_engine::journal::Stamped],
    rate: u32,
    block: usize,
) -> (Box<fades_engine::Lane>, fades_engine::LaneMarks) {
    let (mut writer, marks, lane) = fades_engine::lane(None);
    let replays = drives
        .iter()
        .filter_map(|m| fades_engine::journal::replay::command(&m.event, rate));
    let first = Command::Replay(fades_engine::ReplayMove::Timecode(0, true));
    for (i, command) in std::iter::once(first)
        .chain(replays)
        .take(fades_engine::LANE_CAPACITY)
        .enumerate()
    {
        let entry = fades_engine::LaneEntry {
            frame: (i / 3 * block) as u64,
            command,
            hold: true,
        };
        assert!(writer.push(entry).is_ok());
    }
    (lane, marks)
}

/// The controllers' direct path: another thread pushes mixer and mixer FX
/// values into the same queue while the audio thread renders; the audio
/// thread takes them without allocating or locking, the latest one wins.
#[test]
fn values_from_the_direct_path_do_not_allocate() {
    let rate = 44_100u32;
    let (mut renderer, controller) = channel(rate);
    let sender = controller.command_sender();
    let mut out = vec![0.0f32; 2 * 256];
    renderer.render(&mut out, 2, None);
    let writer = std::thread::spawn(move || {
        for step in 0..=200u16 {
            let v = f32::from(step) / 200.0;
            let commands = [
                Command::Mixer(MixerCommand::Fader(0, v)),
                Command::Mixer(MixerCommand::Filter(1, 0.0)),
                Command::Fx(FxCommand::MixerFxSelect(1, Some(MixerFx::Noise))),
                Command::Fx(FxCommand::MixerFxOn(1, true)),
                Command::Fx(FxCommand::MixerFxKnob(1, v * 2.0 - 1.0)),
            ];
            while !sender.send_all(commands.iter().map(clone_command).collect()) {
                std::thread::yield_now();
            }
        }
    });
    let before = allocations();
    while !writer.is_finished() {
        renderer.render(&mut out, 2, None);
    }
    for _ in 0..4 {
        renderer.render(&mut out, 2, None);
    }
    assert_eq!(allocations() - before, 0, "the audio callback allocated");
    writer.join().expect("the writer ends");
    let mut controller = controller;
    assert!((controller.state().mixer.channels[0].fader - 1.0).abs() < 1e-6);
}

fn clone_command(c: &Command) -> Command {
    match c {
        Command::Mixer(m) => Command::Mixer(*m),
        Command::Fx(FxCommand::MixerFxSelect(i, fx)) => {
            Command::Fx(FxCommand::MixerFxSelect(*i, *fx))
        }
        Command::Fx(FxCommand::MixerFxOn(i, on)) => Command::Fx(FxCommand::MixerFxOn(*i, *on)),
        Command::Fx(FxCommand::MixerFxKnob(i, v)) => Command::Fx(FxCommand::MixerFxKnob(*i, *v)),
        other => panic!("not a direct command: {other:?}"),
    }
}

#[test]
fn the_dvs_log_does_not_allocate() {
    use fades_engine::timecode::log::dvs_tap;
    use fades_engine::timecode::{DeckTimecode, Format, Table, TimecodeDeck, decoder_config};
    let rate = 44_100u32;
    let block = 256usize;
    let (mut renderer, mut controller) = channel(rate);
    let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(block * 4 * 16);
    renderer.set_input(Some(fades_engine::input::InputFeed::new(consumer, 4, 4096)));
    let table = Arc::new(Table::build(Format::TraktorA));
    let config = decoder_config(Format::TraktorA, rate, false, false);
    let samples: Vec<f32> = (0..rate * 30)
        .flat_map(|i| [(i as f32 * 0.02).sin(), (i as f32 * 0.03).sin()])
        .collect();
    let track = Arc::new(Track::from_stereo(rate, samples));
    controller
        .send(Command::Deck(0, DeckCommand::Load(track)))
        .unwrap();
    let deck = TimecodeDeck::for_engine(table, config, (2, 3), DeckTimecode::default());
    controller.send(Command::Timecode(0, Some(deck))).unwrap();
    // Play, back, stop, a lifted needle.
    let input = timecode_input(4.0, rate, |t| match t {
        t if t < 2.0 => 1.0,
        t if t < 2.5 => -1.0,
        _ => 0.0,
    });
    let silence = vec![0.0f32; 4 * rate as usize];
    let mut out = vec![0.0f32; 2 * block];
    let mut render = |producer: &mut rtrb::Producer<f32>, frames: &[f32]| {
        for chunk in frames.chunks(4 * block) {
            for &v in chunk {
                if producer.push(v).is_err() {
                    break;
                }
            }
            renderer.render(&mut out, 2, None);
        }
    };
    render(&mut producer, &input);
    let (tap, mut feed) = dvs_tap(rate, true);
    let before = allocations();
    controller.send(Command::DvsLog(Some(tap))).unwrap();
    render(&mut producer, &input);
    render(&mut producer, &silence);
    render(&mut producer, &input);
    controller.send(Command::DvsLog(None)).unwrap();
    render(&mut producer, &input);
    assert_eq!(allocations() - before, 0, "the DVS log allocated");
    let mut records = 0;
    while feed.events.pop().is_ok() {
        records += 1;
    }
    assert!(records > 3, "{records} records");
    let mut audio = Vec::new();
    feed.clips.as_mut().unwrap()[0].drain(&mut audio);
    assert!(!audio.is_empty(), "the raw input went out");
}
