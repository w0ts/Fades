//! The capture against a real renderer: every move lands on the frame of
//! the callback that carried it out.

use std::sync::Arc;

use super::{Capture, CaptureError, MaterialKind, Origin, SetEvent, Stamped};
use crate::{Command, DeckCommand, MixerCommand, Renderer, Track, channel};

const BLOCK: usize = 256;

fn render(renderer: &mut Renderer, blocks: usize) {
    let mut out = vec![0.0f32; 2 * BLOCK];
    for _ in 0..blocks {
        renderer.render(&mut out, 2, None);
    }
}

fn drain(capture: &mut Capture) -> Vec<Stamped> {
    let mut out = Vec::new();
    capture.drain(&mut out);
    out
}

fn fader(event: &SetEvent) -> Option<f32> {
    match event {
        SetEvent::Mixer(MixerCommand::Fader(0, v)) => Some(*v),
        _ => None,
    }
}

#[test]
fn moves_are_stamped_with_the_frame_of_the_callback_that_carried_them_out() {
    let (mut renderer, controller) = channel(44_100);
    let sender = controller.command_sender();
    // Before the recording: not captured.
    sender
        .send(Command::Mixer(MixerCommand::Fader(0, 0.1)))
        .unwrap();
    render(&mut renderer, 3);
    let mut capture = Capture::start(&sender).unwrap();
    render(&mut renderer, 2);
    sender
        .send_from(Origin::Gesture, Command::Mixer(MixerCommand::Fader(0, 0.5)))
        .unwrap();
    sender
        .send_from(Origin::Gesture, Command::Mixer(MixerCommand::Fader(0, 0.6)))
        .unwrap();
    render(&mut renderer, 1);
    render(&mut renderer, 4);
    sender
        .send(Command::Mixer(MixerCommand::Fader(0, 0.7)))
        .unwrap();
    render(&mut renderer, 1);
    let out = drain(&mut capture);
    let got: Vec<_> = out
        .iter()
        .map(|s| (s.frame, fader(&s.event), s.origin))
        .collect();
    // The journal went in at the callback after the first three; the two
    // gestures came in two callbacks later, the app's move five after.
    let b = BLOCK as u64;
    assert_eq!(
        got,
        [
            (2 * b, Some(0.5), Origin::Gesture),
            (2 * b, Some(0.6), Origin::Gesture),
            (7 * b, Some(0.7), Origin::App),
        ]
    );
    assert_eq!(capture.rate(), Some(44_100));
    assert_eq!(capture.dropped(), 0);
}

#[test]
fn a_stopped_capture_keeps_what_came_before_the_stop_and_nothing_after() {
    let (mut renderer, controller) = channel(44_100);
    let sender = controller.command_sender();
    let mut capture = Capture::start(&sender).unwrap();
    sender
        .send(Command::Mixer(MixerCommand::Crossfader(0.2)))
        .unwrap();
    Capture::close(&sender).unwrap();
    sender
        .send(Command::Mixer(MixerCommand::Crossfader(0.9)))
        .unwrap();
    assert!(!capture.finished());
    render(&mut renderer, 1);
    let out = drain(&mut capture);
    assert_eq!(out.len(), 1);
    assert!(matches!(
        out[0].event,
        SetEvent::Mixer(MixerCommand::Crossfader(v)) if (v - 0.2).abs() < f32::EPSILON
    ));
    assert!(capture.finished());
    // The journal came back through the garbage queue.
    let mut controller = controller;
    controller.collect_garbage();
}

#[test]
fn one_capture_at_a_time() {
    let (_renderer, controller) = channel(44_100);
    let sender = controller.command_sender();
    let _capture = Capture::start(&sender).unwrap();
    assert_eq!(Capture::start(&sender).err(), Some(CaptureError::Running));
}

#[test]
fn a_load_is_marked_by_its_kind_and_keeps_no_material() {
    let (mut renderer, controller) = channel(44_100);
    let sender = controller.command_sender();
    let mut capture = Capture::start(&sender).unwrap();
    let track = Arc::new(Track::from_stereo(44_100, vec![0.0; 2 * 44_100]));
    sender
        .send(Command::Deck(0, DeckCommand::Load(Arc::clone(&track))))
        .unwrap();
    sender.send(Command::Deck(0, DeckCommand::Play)).unwrap();
    render(&mut renderer, 4);
    let out = drain(&mut capture);
    assert!(matches!(
        out[0].event,
        SetEvent::Material(0, MaterialKind::Load)
    ));
    assert!(matches!(out[1].event, SetEvent::Deck(0, DeckCommand::Play)));
    // Only the deck holds the track: the capture let go of nothing it kept.
    assert_eq!(Arc::strong_count(&track), 2);
}

#[test]
fn stems_still_decoding_are_marked_as_a_stems_load_and_a_track_as_partial() {
    let kind = |layers| {
        let partial = Arc::new(crate::GrowingTrack::new(44_100, 1_000, layers));
        match super::project(&Command::Deck(1, DeckCommand::LoadPartial(partial))) {
            Some(SetEvent::Material(1, kind)) => kind,
            other => panic!("not a load: {other:?}"),
        }
    };
    assert_eq!(kind(crate::STEMS), MaterialKind::LoadStems);
    assert_eq!(kind(1), MaterialKind::LoadPartial);
}

#[test]
fn moves_carried_out_while_no_stream_renders_keep_the_last_frame() {
    let (mut renderer, controller) = channel(44_100);
    let sender = controller.command_sender();
    let mut capture = Capture::start(&sender).unwrap();
    render(&mut renderer, 2);
    sender
        .send(Command::Mixer(MixerCommand::MasterVolume(0.4)))
        .unwrap();
    renderer.drain_idle();
    let out = drain(&mut capture);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].frame, 2 * BLOCK as u64);
}

#[test]
fn the_preview_deck_and_taps_are_not_recorded() {
    let (mut renderer, controller) = channel(44_100);
    let sender = controller.command_sender();
    let mut capture = Capture::start(&sender).unwrap();
    sender.send(Command::Preview(DeckCommand::Play)).unwrap();
    sender
        .send(Command::Deck(crate::EDITOR, DeckCommand::Play))
        .unwrap();
    sender.send(Command::MasterTick(true)).unwrap();
    render(&mut renderer, 1);
    let out = drain(&mut capture);
    assert_eq!(out.len(), 1);
    assert!(matches!(out[0].event, SetEvent::MasterTick(true)));
}

#[test]
fn a_load_held_for_its_deck_to_fade_is_stamped_when_taken_and_holds_what_follows() {
    let (mut renderer, controller) = channel(44_100);
    let sender = controller.command_sender();
    let loud: Vec<f32> = (0..44_100 * 4).map(|i| (i as f32 * 0.05).sin()).collect();
    let a = Arc::new(Track::from_stereo(44_100, loud.clone()));
    sender.send(Command::Deck(0, DeckCommand::Load(a))).unwrap();
    sender.send(Command::Deck(0, DeckCommand::Play)).unwrap();
    render(&mut renderer, 20);
    let mut capture = Capture::start(&sender).unwrap();
    render(&mut renderer, 1);
    let b = Arc::new(Track::from_stereo(44_100, loud));
    sender.send(Command::Deck(0, DeckCommand::Load(b))).unwrap();
    sender
        .send(Command::Mixer(MixerCommand::Crossfader(0.5)))
        .unwrap();
    render(&mut renderer, 40);
    let out = drain(&mut capture);
    assert!(matches!(
        out[0].event,
        SetEvent::Material(0, MaterialKind::Load)
    ));
    // Sent at the second callback and taken off the queue there (its fade
    // starts there: a playback holds it the same way); what follows waited
    // until the deck fell silent.
    assert_eq!(out[0].frame, BLOCK as u64);
    assert!(
        out[1].frame > out[0].frame,
        "the crossfader waited behind the load"
    );
}

#[test]
fn the_recorder_gathers_on_its_own_thread_until_stopped() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let (mut renderer, controller) = channel(44_100);
    let sender = controller.command_sender();
    let file = Shared::default();
    let recorder = super::Recorder::start(&sender, Box::new(file.clone()), 7).unwrap();
    let done = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&done);
    let audio = std::thread::spawn(move || {
        while !flag.load(Ordering::Relaxed) {
            render(&mut renderer, 1);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    });
    for i in 0..100u8 {
        sender
            .send_from(
                Origin::Gesture,
                Command::Mixer(MixerCommand::Fader(0, f32::from(i) / 100.0)),
            )
            .unwrap();
        std::thread::sleep(std::time::Duration::from_micros(200));
    }
    let recorded = recorder.stop().map_err(|(_, e)| e).unwrap();
    done.store(true, Ordering::Relaxed);
    audio.join().unwrap();
    assert_eq!(recorded.moves, 101, "the reseed, then the faders");
    assert!(!recorded.cut_short);
    assert_eq!(recorded.dropped, 0);
    assert_eq!(recorded.rate, Some(44_100));
    let stream = super::codec::read_stream(&file.bytes());
    assert_eq!(stream.moves.len(), 101);
    assert!(matches!(stream.moves[0].event, SetEvent::Reseed(7)));
    assert_eq!(stream.moves[0].frame, 0);
    assert!(stream.moves.windows(2).all(|w| w[0].frame <= w[1].frame));
    assert!(!stream.checkpoints.is_empty(), "one at the start at least");
    assert_eq!(stream.checkpoints[0].frame, 0);
}

/// A sink the test reads back.
#[derive(Clone, Default)]
struct Shared(Arc<std::sync::Mutex<Vec<u8>>>);

impl Shared {
    fn bytes(&self) -> Vec<u8> {
        self.0.lock().unwrap().clone()
    }
}

impl std::io::Write for Shared {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn checkpoints_come_at_the_start_and_once_a_second() {
    let (mut renderer, controller) = channel(44_100);
    let sender = controller.command_sender();
    let a = Arc::new(Track::from_stereo(44_100, vec![0.1; 2 * 44_100 * 10]));
    sender.send(Command::Deck(1, DeckCommand::Load(a))).unwrap();
    sender.send(Command::Deck(1, DeckCommand::Play)).unwrap();
    render(&mut renderer, 10);
    let mut capture = Capture::start(&sender).unwrap();
    render(&mut renderer, 2 * 44_100 / BLOCK + 4);
    let mut marks = Vec::new();
    drain(&mut capture);
    capture.drain_checkpoints(&mut marks);
    assert_eq!(marks.len(), 3, "{marks:?}");
    assert_eq!(marks[0].frame, 0);
    assert!(marks[0].decks[1].loaded && marks[0].decks[1].playing);
    let start = marks[0].decks[1].position_s;
    assert!(
        (start - 10.0 * BLOCK as f64 / 44_100.0).abs() < 1e-3,
        "{start}"
    );
    assert!(marks[1].frame >= 44_100 && marks[1].frame < 44_100 + BLOCK as u64);
    assert!(marks[2].decks[1].position_s > marks[1].decks[1].position_s);
}

/// A tone that changes so that any offset shows.
fn tone(seconds: usize, step: f32) -> Arc<Track> {
    let samples = (0..44_100 * seconds)
        .flat_map(|i| {
            let v = (i as f32 * step).sin() * 0.5;
            [v, -v]
        })
        .collect();
    Arc::new(Track::from_stereo(44_100, samples))
}

/// A recording's moves played into a fresh renderer through a lane sound
/// the same, bit for bit, as when they were recorded: a held load
/// included.
#[test]
fn moves_played_back_through_a_lane_sound_as_recorded() {
    let tracks = [tone(6, 0.013), tone(6, 0.021)];
    let (mut a, controller) = channel(44_100);
    let sender = controller.command_sender();
    let mut capture = Capture::start(&sender).unwrap();
    let mut heard = Vec::new();
    let mut out = vec![0.0f32; 2 * BLOCK];
    let script: [(usize, Command); 8] = [
        (
            0,
            Command::Deck(0, DeckCommand::Load(Arc::clone(&tracks[0]))),
        ),
        (2, Command::Deck(0, DeckCommand::Play)),
        (10, Command::Mixer(MixerCommand::Fader(0, 0.5))),
        (12, Command::Mixer(MixerCommand::Crossfader(0.2))),
        (30, Command::Deck(0, DeckCommand::Seek { seconds: 2.0 })),
        // Over the playing deck: held for its fade.
        (
            40,
            Command::Deck(0, DeckCommand::Load(Arc::clone(&tracks[1]))),
        ),
        (40, Command::Mixer(MixerCommand::Fader(0, 0.9))),
        (44, Command::Deck(0, DeckCommand::Play)),
    ];
    let mut script = script.into_iter().peekable();
    for block in 0..80 {
        while script.peek().is_some_and(|(at, _)| *at == block) {
            let (_, c) = script.next().unwrap();
            sender.send_from(Origin::Gesture, c).unwrap();
        }
        a.render(&mut out, 2, None);
        heard.extend_from_slice(&out);
    }
    let moves = drain(&mut capture);
    // The same moves into a fresh renderer, its loads with the same tracks.
    let (mut b, mut controller) = channel(44_100);
    let (mut writer, _marks, lane) = crate::lane(None);
    let mut loads = tracks.iter();
    for m in &moves {
        let command = match &m.event {
            SetEvent::Material(d, _) => {
                Command::Deck(*d, DeckCommand::Load(Arc::clone(loads.next().unwrap())))
            }
            e => super::replay::command(e, 44_100).unwrap(),
        };
        let entry = crate::LaneEntry {
            frame: m.frame,
            command,
            hold: true,
        };
        assert!(writer.push(entry).is_ok());
    }
    controller.send(Command::Lane(Some(lane))).unwrap();
    let mut played = Vec::new();
    for _ in 0..80 {
        b.render(&mut out, 2, None);
        played.extend_from_slice(&out);
    }
    let first = heard
        .iter()
        .zip(&played)
        .position(|(x, y)| x.to_bits() != y.to_bits());
    assert_eq!(first, None, "the first sample that differs");
    assert!(heard.iter().any(|x| x.abs() > 0.1), "it sounded");
}

#[test]
fn a_cue_press_is_kept_as_where_it_landed_and_reads_back_alike() {
    use crate::{CueKind, CueMove, HOTCUES, HotcuePoint};
    let (mut renderer, controller) = channel(44_100);
    let sender = controller.command_sender();
    sender
        .send(Command::Deck(0, DeckCommand::Load(tone(4, 0.02))))
        .unwrap();
    let mut hotcues = [None; HOTCUES];
    hotcues[0] = Some(HotcuePoint {
        start_s: 2.0,
        kind: CueKind::Cue,
        loop_s: None,
    });
    sender
        .send(Command::Deck(0, DeckCommand::SetHotcues(hotcues, 1)))
        .unwrap();
    render(&mut renderer, 2);
    let mut capture = Capture::start(&sender).unwrap();
    render(&mut renderer, 1);
    for c in [
        DeckCommand::Hotcue(0),
        DeckCommand::Hotcue(3),
        DeckCommand::CueDown,
        DeckCommand::Play,
    ] {
        sender.send(Command::Deck(0, c)).unwrap();
        render(&mut renderer, 1);
    }
    let out = drain(&mut capture);
    let got: Vec<_> = out
        .iter()
        .map(|s| match &s.event {
            SetEvent::Deck(0, DeckCommand::Landed(l)) => Some((l.what, l.seconds(), l.rate)),
            _ => None,
        })
        .collect();
    assert_eq!(
        got,
        [
            Some((CueMove::HotcueJump(0), 2.0, 44_100)),
            // Stopped: the jump lands at once, and the pad and CUE take
            // the point where it landed.
            Some((CueMove::HotcueSet(3), 2.0, 44_100)),
            Some((CueMove::CueDown, 2.0, 44_100)),
            None,
        ]
    );
    // Through the set's encoding and back, alike.
    for m in &out {
        let mut w = Vec::new();
        super::Wire::put(&m.event, &mut w);
        let back = <SetEvent as super::Wire>::get(&mut super::wire::Reader::new(&w)).unwrap();
        assert_eq!(format!("{back:?}"), format!("{:?}", m.event));
    }
    // A set written before keeps the press, which plays as it did.
    let old = SetEvent::Deck(0, DeckCommand::Hotcue(2));
    assert!(matches!(
        super::replay::command(&old, 44_100),
        Some(Command::Deck(0, DeckCommand::Hotcue(2)))
    ));
}
