//! The Digitone's side: live control, the first requests of a
//! connection, the acts, the messages, the transport rule.

use super::Rig;
use crate::act::{Act, ActKind};
use crate::host::{Facts, LIVE_WAKE_MS, Session};
use crate::live::NOTES;
use crate::live::types::{
    CMD_GRID, CMD_LIVE, CMD_MESSAGE, CMD_PLAY, CMD_SCALE, CMD_STEP, CMD_STEPS, CMD_TRACK,
    CMD_TRANSPORT, PlayOp, TR_PAUSE, TR_PLAY, TR_STOP,
};
use crate::lpx::frame::SIDE0;
use crate::surface::SIDE_START_STOP;

#[test]
fn nothing_but_live_control_goes_before_it_is_live() {
    let mut r = Rig::new();
    r.host.act(Act::new(ActKind::NoteOn, 0, 60), 0);
    r.pump(0);
    assert_eq!(r.dn2.got.len(), 1);
    assert_eq!(r.dn2.got[0][2..], [CMD_LIVE, 0]); // LIVE STATUS first
}

#[test]
fn live_on_asks_for_the_note_push_and_keeps_the_others_bits() {
    let mut r = Rig::new();
    r.dn2.push = 0x04;
    r.go_live(1000);
    assert_eq!(r.last(CMD_LIVE), Some(vec![1, 0x04 | NOTES]));
}

#[test]
fn once_live_the_track_is_selected_and_play_grid_and_scale_are_probed() {
    let mut r = Rig::new();
    r.go_live(1000);
    let from = r.dn2.got.len();
    r.pump(2010);
    assert_eq!(r.sent(from, CMD_TRACK), 1);
    assert_eq!(r.last(CMD_TRACK), Some(vec![r.host.surface().track()]));
    assert_eq!(r.sent(from, CMD_PLAY), 1);
    assert_eq!(r.sent(from, CMD_GRID), 1);
    assert_eq!(r.sent(from, CMD_SCALE), 1);
    assert_eq!(
        r.sent(from, CMD_TRANSPORT),
        0,
        "the host leads the transport"
    );
    let from = r.dn2.got.len();
    r.pump(2020);
    assert_eq!(r.sent(from, CMD_TRACK), 0, "once per connection");
    assert_eq!(r.sent(from, CMD_PLAY), 0);
}

#[test]
fn the_pads_acts_become_play_requests() {
    let mut r = Rig::new();
    r.go_live(1000);
    let mut on = Act::new(ActKind::NoteOn, 2, 64);
    on.vel = 90;
    r.host.act(on, 1100);
    r.host.act(Act::new(ActKind::NoteOff, 2, 64), 1110);
    r.host.act(Act::new(ActKind::TrackOn, 5, 0), 1120);
    r.host.act(Act::new(ActKind::TrackOff, 5, 0), 1130);
    let from = r.dn2.got.len();
    r.pump(1140);
    let plays: Vec<Vec<u8>> = r.dn2.got[from..]
        .iter()
        .filter(|b| b[2] == CMD_PLAY)
        .map(|b| b[3..].to_vec())
        .collect();
    assert_eq!(
        plays[..4],
        [
            vec![2, PlayOp::On as u8, 64, 90],
            vec![2, PlayOp::Off as u8, 64, 0],
            vec![5, PlayOp::Default as u8, 0, 0],
            vec![5, PlayOp::Off as u8, 255, 0],
        ]
    );
}

#[test]
fn a_chord_step_write_takes_the_tracks_own_length_and_is_read_back() {
    let mut r = Rig::new();
    r.go_live(1000);
    r.pump(1010);
    let mut a = Act::new(ActKind::Step, 0, 60);
    a.step = 3;
    a.op = 3; // add to the chord
    a.vel = 255;
    a.len = 1; // the surface's first-write flag
    r.host.act(a, 2000);
    r.pump(2000);
    assert_eq!(r.last(CMD_STEP), Some(vec![0, 3, 3, 60, 255, 255]));
    assert_eq!(r.host.next_wake_ms(2000), 60);
}

#[test]
fn start_stop_is_the_hosts_deck_and_never_the_digitones_transport() {
    let mut r = Rig::new();
    r.go_live(1000);
    let from = r.dn2.got.len();
    r.host.act(Act::new(ActKind::Transport, 0, 0), 1100);
    r.pump(1100);
    let mut a = Act::new(ActKind::Dn2Transport, 0, 0);
    a.vel = TR_PLAY;
    r.host.act(a, 1200);
    r.pump(1200);
    a.vel = TR_STOP;
    r.host.act(a, 1300);
    r.pump(1300);
    a.vel = TR_PAUSE;
    r.host.act(a, 1400);
    r.pump(1400);
    assert_eq!(r.sessions, [Session::Toggle, Session::Start, Session::Stop]);
    assert_eq!(r.sent(from, CMD_TRANSPORT), 0);
}

#[test]
fn the_start_stop_button_says_so_on_the_digitones_screen() {
    let mut r = Rig::new();
    r.go_live(1000);
    r.pump(1010);
    let cc = r
        .host
        .pad()
        .model()
        .number(SIDE0 + usize::from(SIDE_START_STOP));
    let from = r.dn2.got.len();
    r.host.from_pad(&[0xB0, cc, 127], 1100);
    assert_eq!(r.host.next_wake_ms(1100), 0, "queued requests: pump now");
    r.pump(1100);
    assert_eq!(r.sessions, [Session::Toggle]);
    assert_eq!(r.sent(from, CMD_MESSAGE), 1);
    let m = r.last(CMD_MESSAGE).expect("a message");
    assert_eq!(m[0], 0, "the Digitone's own time");
    assert_eq!(&m[1..], b"START");
}

#[test]
fn the_hosts_deck_lights_start_stop_and_peers_are_told() {
    let mut r = Rig::new();
    r.go_live(1000);
    r.host.facts(Facts {
        playing: true,
        tick16: Some(40),
        peers: true,
    });
    r.pump(1100);
    assert!(!r.host.surface().dn2_leads());
    let cc = r
        .host
        .pad()
        .model()
        .number(SIDE0 + usize::from(SIDE_START_STOP));
    r.host.from_pad(&[0xB0, cc, 127], 1200);
    r.pump(1200);
    let m = r.last(CMD_MESSAGE).expect("a message");
    assert_eq!(&m[1..], b"STOP", "the deck plays: the press stops it");
}

#[test]
fn a_real_time_byte_sends_nothing() {
    let mut r = Rig::new();
    r.go_live(1000);
    r.pump(1010);
    let from = r.dn2.got.len();
    for b in [0xFA, 0xF8, 0xFC] {
        r.host.from_dn2(&[b], 1100);
    }
    assert_eq!(r.dn2.got.len(), from);
    assert!(r.host.next_wake_ms(1100) <= LIVE_WAKE_MS);
}

#[test]
fn a_step_mode_reads_its_pages() {
    let mut r = Rig::new();
    r.go_live(1000);
    r.pump(1010);
    // Custom (top button 6) enters the step mode
    let cc = r.host.pad().model().number(crate::lpx::frame::TOP0 + 6);
    r.host.from_pad(&[0xB0, cc, 127], 1100);
    r.host.from_pad(&[0xB0, cc, 0], 1110);
    let from = r.dn2.got.len();
    r.pump(1120);
    assert!(r.sent(from, CMD_STEPS) >= 1, "the pages are read at once");
}
