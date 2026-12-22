use super::*;

const MAJOR_SC: Scale = Scale::from_mask("Major", 0xAB5);
const PENT: Scale = Scale::from_mask("Pent", 0x4A9);

fn state(l: Layout, key: u8, octave: u8, absolute: bool) -> Notes {
    let mut s = Notes::default();
    s.set_layout(l);
    s.key = key;
    s.octave = octave;
    s.absolute = absolute;
    s
}

fn note(s: Notes, sc: &Scale, x: u8, y: u8) -> Option<u8> {
    s.pad(sc, x, y).note
}

/// The pads (bit y * 8 + x) that play `n`.
fn pads_with_note(s: Notes, sc: &Scale, n: u8) -> u64 {
    (0..8u8)
        .flat_map(|y| (0..8u8).map(move |x| (x, y)))
        .filter(|&(x, y)| s.pad(sc, x, y).note == Some(n))
        .fold(0, |m, (x, y)| m | 1 << (y * 8 + x))
}

#[test]
fn defaults() {
    let s = Notes::default();
    assert_eq!(s.layout, Layout::Diatonic);
    assert_eq!(
        (s.key, s.octave, s.absolute, s.horizontal, s.track),
        (0, 3, false, true, 0)
    );
}

#[test]
fn chromatic_relative() {
    let s = state(Layout::Chromatic, 0, 3, false);
    assert_eq!(note(s, &MAJOR_SC, 0, 0), Some(48));
    assert_eq!(note(s, &MAJOR_SC, 1, 0), Some(49));
    assert_eq!(note(s, &MAJOR_SC, 7, 0), Some(55));
    assert_eq!(note(s, &MAJOR_SC, 0, 1), Some(53), "a row up is a fourth");
    assert_eq!(note(s, &MAJOR_SC, 5, 0), Some(53));
    assert_eq!(note(s, &MAJOR_SC, 0, 7), Some(83));
    let s = state(Layout::Chromatic, 2, 3, false);
    assert_eq!(note(s, &MAJOR_SC, 0, 0), Some(50));
}

#[test]
fn chromatic_absolute() {
    let s = state(Layout::Chromatic, 2, 3, true);
    assert_eq!(note(s, &MAJOR_SC, 0, 0), Some(48));
    assert_eq!(note(s, &MAJOR_SC, 2, 0), Some(50));
}

#[test]
fn diatonic() {
    let s = state(Layout::Diatonic, 0, 3, false);
    assert_eq!(note(s, &MAJOR_SC, 0, 0), Some(48));
    assert_eq!(note(s, &MAJOR_SC, 1, 0), Some(50));
    assert_eq!(note(s, &MAJOR_SC, 6, 0), Some(59));
    assert_eq!(note(s, &MAJOR_SC, 7, 0), Some(60));
    assert_eq!(note(s, &MAJOR_SC, 0, 1), Some(53));
    assert_eq!(note(s, &MAJOR_SC, 0, 3), Some(64));
    assert_eq!(note(s, &PENT, 5, 0), Some(60));
    assert_eq!(note(s, &PENT, 4, 0), Some(58));
    let s = state(Layout::Diatonic, 2, 3, true);
    assert_eq!(note(s, &MAJOR_SC, 0, 0), Some(49));
    let s = state(Layout::Diatonic, 0, 3, true);
    assert_eq!(note(s, &MAJOR_SC, 0, 0), Some(48));
}

#[test]
fn chords() {
    let s = state(Layout::Chords, 0, 3, false);
    assert!(!s.horizontal);
    assert_eq!(note(s, &MAJOR_SC, 0, 0), Some(48));
    assert_eq!(note(s, &MAJOR_SC, 0, 1), Some(50));
    assert_eq!(note(s, &MAJOR_SC, 0, 7), Some(60));
    assert_eq!(note(s, &MAJOR_SC, 1, 0), Some(52));
    assert_eq!(note(s, &MAJOR_SC, 2, 0), Some(55));
}

#[test]
fn flags() {
    let s = state(Layout::Chromatic, 0, 3, false);
    let p = s.pad(&MAJOR_SC, 0, 0);
    assert!(p.root && p.in_scale);
    let p = s.pad(&MAJOR_SC, 1, 0);
    assert!(!p.root && !p.in_scale);
    let p = s.pad(&MAJOR_SC, 2, 0);
    assert!(!p.root && p.in_scale);
    let p = s.pad(&MAJOR_SC, 2, 2);
    assert!(p.root && p.note == Some(60));
}

#[test]
fn outside_midi_range() {
    let s = state(Layout::Chromatic, 0, 7, false);
    assert_eq!(note(s, &MAJOR_SC, 7, 0), Some(103));
    assert_eq!(note(s, &MAJOR_SC, 0, 7), None);
}

#[test]
fn octave_and_layout_limits() {
    let mut s = Notes::default();
    (0..20).for_each(|_| s.octave_step(1));
    assert_eq!(s.octave, 5);
    (0..20).for_each(|_| s.octave_step(-1));
    assert_eq!(s.octave, 0);
    s.set_layout(Layout::Chromatic);
    (0..20).for_each(|_| s.octave_step(1));
    assert_eq!(s.octave, 6);
    s.set_layout(Layout::Diatonic);
    assert_eq!(s.octave, 5);
}

#[test]
fn track_step() {
    let mut s = Notes::default();
    s.track_step(-1);
    assert_eq!(s.track, 0);
    (0..40).for_each(|_| s.track_step(1));
    assert_eq!(s.track, 15);
    s.track_step(-1);
    assert_eq!(s.track, 14);
}

#[test]
fn one_note_lights_every_pad_with_its_pitch() {
    let s = state(Layout::Chromatic, 0, 3, false);
    assert_eq!(pads_with_note(s, &MAJOR_SC, 53), (1 << 5) | (1 << 8));
    assert_eq!(pads_with_note(s, &MAJOR_SC, 20), 0);
    let s = state(Layout::Diatonic, 0, 3, false);
    let m = pads_with_note(s, &MAJOR_SC, 53);
    assert!(m & (1 << 8) != 0 && m & (1 << 3) != 0);
}

#[test]
fn colours() {
    let pad = |n: u8, root, highlight, in_scale, minor_only| Pad {
        note: Some(n),
        root,
        highlight,
        in_scale,
        minor_only,
    };
    let mut root = pad(60, true, false, true, false);
    let inside = pad(62, false, false, true, false);
    let high = pad(64, false, true, true, false);
    let mut out = pad(61, false, false, false, false);
    let none = Pad::default();
    assert_eq!(color(&root, false), COLOR_ROOT);
    assert_eq!(color(&inside, false), COLOR_IN_SCALE);
    assert_eq!(color(&high, false), COLOR_HIGHLIGHT);
    root.highlight = true;
    assert_eq!(color(&root, false), COLOR_ROOT, "the root wins");
    assert_eq!(color(&high, true), COLOR_PLAYING);
    assert_eq!(color(&out, false), COLOR_OUT_OF_SCALE);
    assert_eq!(color(&none, false), 0);
    assert_eq!(
        [
            COLOR_ROOT,
            COLOR_HIGHLIGHT,
            COLOR_IN_SCALE,
            COLOR_OUT_OF_SCALE,
            COLOR_MINOR_ONLY,
            COLOR_PLAYING
        ],
        [49, 37, 38, 43, 46, 21]
    );
    out.minor_only = true;
    assert_eq!(color(&out, false), COLOR_MINOR_ONLY);
    assert_eq!(color(&out, true), COLOR_PLAYING);
    assert_eq!(color(&none, true), 0);
}

#[test]
fn highlight_is_the_third_and_fifth_step_of_the_scale() {
    let two = Scale::from_mask("Two", 0x081);
    let mut s = Notes {
        layout: Layout::Chromatic,
        ..Notes::default()
    };
    for x in 0..8 {
        assert_eq!(s.pad(&MAJOR_SC, x, 0).highlight, x == 4 || x == 7, "x {x}");
    }
    let p = s.pad(&PENT, 5, 0);
    assert!(p.note == Some(53) && p.highlight && p.in_scale);
    let p = s.pad(&PENT, 2, 0);
    assert!(p.note == Some(50) && !p.highlight && !p.in_scale);
    s.set_layout(Layout::Diatonic);
    for x in 0..5 {
        assert_eq!(s.pad(&PENT, x, 0).highlight, x == 2 || x == 4);
    }
    assert!((0..8).all(|x| !s.pad(&two, x, 0).highlight));
}

/// The colours of the 12 notes above C against a scale.
fn colours_of_a_row(sc: &Scale) -> [u8; 12] {
    let s = state(Layout::Chromatic, 0, 3, false);
    let mut out = [0; 12];
    for x in 0..8u8 {
        out[usize::from(x)] = color(&s.pad(sc, x, 0), false);
    }
    for x in 0..4u8 {
        out[8 + usize::from(x)] = color(&s.pad(sc, x + 3, 1), false);
    }
    out
}

#[test]
fn a_scale_of_twelve_is_coloured_against_major() {
    let chrom = Scale::from_mask("Chromatic", 0xFFF);
    let minor = Scale::from_mask("Minor", 0x5AD);
    let c = colours_of_a_row(&chrom);
    assert_eq!(c[0], COLOR_ROOT);
    assert!([2, 5, 9, 11].iter().all(|&i| c[i] == COLOR_IN_SCALE));
    assert!(c[4] == COLOR_HIGHLIGHT && c[7] == COLOR_HIGHLIGHT);
    assert!([3, 8, 10].iter().all(|&i| c[i] == COLOR_MINOR_ONLY));
    assert!(c[1] == COLOR_OUT_OF_SCALE && c[6] == COLOR_OUT_OF_SCALE);
    let c = colours_of_a_row(&MAJOR_SC);
    assert!(c[3] == COLOR_MINOR_ONLY && c[1] == COLOR_OUT_OF_SCALE && c[4] == COLOR_HIGHLIGHT);
    let c = colours_of_a_row(&minor);
    assert!(c[3] == COLOR_HIGHLIGHT && c[4] == COLOR_OUT_OF_SCALE && c[1] == COLOR_OUT_OF_SCALE);
    assert_eq!(c[8], COLOR_IN_SCALE);
    assert!(c.iter().all(|&x| x != COLOR_MINOR_ONLY));
    assert!(
        colours_of_a_row(&PENT)
            .iter()
            .all(|&x| x != COLOR_MINOR_ONLY)
    );
}

#[test]
fn set_octave() {
    let mut s = Notes::default();
    assert_eq!(s.octaves(), 6);
    s.set_octave(5);
    assert_eq!(s.octave, 5);
    s.set_octave(6);
    assert_eq!(s.octave, 5);
    s.set_octave(0);
    assert_eq!(s.octave, 0);
    s.set_layout(Layout::Chromatic);
    assert_eq!(s.octaves(), 7);
    s.set_octave(6);
    assert_eq!(s.octave, 6);
    s.set_octave(7);
    assert_eq!(s.octave, 6);
    s.set_layout(Layout::Chords);
    assert_eq!(s.octaves(), 7);
}

#[test]
fn the_keyboard_has_sixteen_different_notes() {
    let s = Notes::default();
    let keys: Vec<u8> = (0..16).filter_map(|i| s.key(&MAJOR_SC, i).note).collect();
    assert_eq!(
        keys,
        [
            48, 50, 52, 53, 55, 57, 59, 60, 62, 64, 65, 67, 69, 71, 72, 74
        ]
    );
    let mut c = s;
    c.set_layout(Layout::Chords);
    assert_eq!(
        c.key(&MAJOR_SC, 4).note,
        Some(55),
        "chords: the diatonic keys"
    );
}
