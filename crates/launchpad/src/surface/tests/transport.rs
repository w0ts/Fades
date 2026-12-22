//! Start / stop: the host's transport or the Digitone's.

use super::*;
use crate::live::types::{Live7, NO_PATTERN, TR_PLAY, TR_PLAYING, TR_STOP, TR_STOPPED};

fn press_start_stop(s: &mut Surface) -> Act {
    let out = acts(s, side(SIDE_START_STOP, 127));
    assert_eq!(out.len(), 1);
    out[0]
}

fn scene5(s: &Surface) -> u8 {
    side_colour(s, SIDE_START_STOP)
}

/// Live, no peers, the Digitone answered TRANSPORT (stopped).
fn dn2_leads() -> Surface {
    let mut s = fresh();
    s.tick(1000);
    s.on_dn2_transport(Some(TR_STOPPED));
    s
}

fn st7(transport: u8) -> Live7 {
    Live7 {
        transport,
        playing: 0,
        next: NO_PATTERN,
        ..Live7::default()
    }
}

#[test]
fn the_start_stop_scene_button() {
    let mut s = fresh();
    assert_eq!(press_start_stop(&mut s).kind, ActKind::Transport);
    assert_eq!(msg(&mut s), "START");
    empty(&acts(&mut s, side(SIDE_START_STOP, 0)));
    empty(&acts(&mut s, side(1, 127)));
    s.set_transport(true);
    assert_eq!(scene5(&s), GREEN);
    assert_eq!(press_start_stop(&mut s).kind, ActKind::Transport);
    assert_eq!(msg(&mut s), "STOP");
    s.set_transport(false);
    assert_eq!(scene5(&s), GREEN_THIRD);
}

#[test]
fn without_peers_the_digitone_leads_and_the_host_is_not_touched() {
    let mut s = dn2_leads();
    assert!(s.dn2_leads());
    assert_eq!(scene5(&s), GREEN_THIRD);
    let a = press_start_stop(&mut s);
    assert_eq!((a.kind, a.vel), (ActKind::Dn2Transport, TR_PLAY));
    assert_eq!(msg(&mut s), "START");
    assert_eq!(scene5(&s), GREEN);
    s.tick(3000);
    assert_eq!(s.on_live7(&st7(TR_PLAYING)), None);
    let a = press_start_stop(&mut s);
    assert_eq!((a.kind, a.vel), (ActKind::Dn2Transport, TR_STOP));
    assert_eq!(msg(&mut s), "STOP");
    s.set_transport(true);
    s.tick(9000);
    assert_eq!(s.on_live7(&st7(TR_STOPPED)), None);
    assert_eq!(scene5(&s), GREEN_THIRD);
    s.set_stage8(false, true);
    assert_eq!(msg(&mut s), "");
    assert!(!s.dn2_leads());
    s.set_stage8(false, true);
    assert_eq!(msg(&mut s), "");
    assert_eq!(press_start_stop(&mut s).kind, ActKind::Transport);
    assert_eq!(scene5(&s), GREEN);
}

#[test]
fn before_the_answer_and_with_peers_the_host_leads() {
    let mut s = fresh();
    assert_eq!(press_start_stop(&mut s).kind, ActKind::Transport);
    let mut s = dn2_leads();
    s.set_peers(true);
    assert!(!s.dn2_leads());
    assert_eq!(press_start_stop(&mut s).kind, ActKind::Transport);
    s.tick(6000);
    let st = st7(TR_PLAYING);
    assert_eq!(s.on_live7(&st), Some(true));
    s.tick(6100);
    s.set_transport(true);
    assert_eq!(s.on_live7(&st), None);
    assert_eq!(scene5(&s), GREEN);
    s.set_live(State::Asking, true, true);
    s.set_peers(false);
    s.set_live(State::Live, true, true);
    assert!(!s.dn2_leads());
    assert_eq!(s.on_dn2_transport(None), None);
    assert!(!s.dn2_leads());
    s.on_dn2_transport(Some(TR_STOPPED));
    assert!(s.dn2_leads());
}
