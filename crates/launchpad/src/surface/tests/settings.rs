//! The remembered settings taken from and given to the surface.

use super::*;
use crate::mixer::View;
use crate::note::Layout;
use crate::prefs::Prefs;
use crate::scales;
use crate::step::Kind;

#[test]
fn a_fresh_surface_is_the_defaults() {
    assert_eq!(Surface::new().prefs(), Prefs::default());
}

#[test]
fn the_settings_survive_a_restart() {
    let mut a = Surface::new();
    a.notes.set_layout(Layout::Chromatic);
    a.notes.set_octave(6);
    a.notes.absolute = true;
    a.track_pads = TrackPads::Trigger;
    a.step_kind = Kind::Drum;
    a.mix.scene(1);
    a.follow = true;
    a.fixed_vel = true;
    let p = a.prefs();
    let q = Prefs::from_bytes(&p.to_bytes());
    let mut b = Surface::new();
    b.apply_prefs(&q);
    assert_eq!((b.notes.layout, b.notes.octave), (Layout::Chromatic, 6));
    assert!(b.notes.absolute && b.follow && b.fixed_vel);
    assert_eq!(b.track_pads, TrackPads::Trigger);
    assert_eq!((b.step_kind, b.step.kind), (Kind::Drum, Kind::Drum));
    assert_eq!(b.mix.view(), View::Pan);
    assert_eq!(b.prefs(), p);
}

#[test]
fn chords_keep_their_orientation_and_the_diatonic_switch_is_restored() {
    let mut a = Surface::new();
    a.notes.set_layout(Layout::Chords);
    let mut b = Surface::new();
    b.apply_prefs(&a.prefs());
    assert_eq!(
        (b.notes.layout, b.notes.horizontal),
        (Layout::Chords, false)
    );
    let mut a = Surface::new();
    a.notes.horizontal = false;
    b.apply_prefs(&a.prefs());
    assert_eq!(
        (b.notes.layout, b.notes.horizontal),
        (Layout::Diatonic, false)
    );
}

#[test]
fn an_octave_the_layout_does_not_have_changes_nothing() {
    let mut b = Surface::new();
    let p = Prefs {
        layout: Layout::Diatonic,
        octave: 6,
        ..Prefs::default()
    };
    b.apply_prefs(&p);
    assert_eq!(b.notes.octave, 3);
}

#[test]
fn the_scale_and_the_key_are_not_remembered() {
    let mut a = Surface::new();
    a.scale = scales::get(11).unwrap();
    a.notes.key = 7;
    let mut b = Surface::new();
    b.apply_prefs(&a.prefs());
    assert_eq!((scale_idx(&b), b.notes.key), (Some(scales::MAJOR), 0));
}
