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
fn a_load_held_for_its_deck_to_fade_is_stamped_when_it_lands_and_holds_what_follows() {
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
    // Sent at the second callback; carried out once the deck fell silent.
    assert!(out[0].frame > BLOCK as u64, "{}", out[0].frame);
    assert_eq!(
        out[1].frame, out[0].frame,
        "the crossfader waited behind the load"
    );
}

#[test]
fn the_recorder_gathers_on_its_own_thread_until_stopped() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let (mut renderer, controller) = channel(44_100);
    let sender = controller.command_sender();
    let recorder = super::Recorder::start(&sender).unwrap();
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
    assert_eq!(recorded.moves.len(), 100);
    assert!(!recorded.cut_short);
    assert_eq!(recorded.dropped, 0);
    assert_eq!(recorded.rate, Some(44_100));
    assert!(recorded.moves.windows(2).all(|w| w[0].frame <= w[1].frame));
}
