//! The Digitone II's own 36 scales, in its order: the index is the one
//! its live control uses (SCALE reads it, SCALE SET writes it). The masks
//! are its table (bit k: the note k semitones above the root).

use crate::note::Scale;

pub const COUNT: usize = 36;

/// The places the scale page's relative pad needs.
pub const CHROMATIC: usize = 0;
pub const MAJOR: usize = 1;
pub const MINOR: usize = 6;
pub const MINOR_PENTATONIC: usize = 8;
pub const MAJOR_PENTATONIC: usize = 9;
pub const MELODIC_MINOR: usize = 10;
pub const HARMONIC_MINOR: usize = 11;

const MASKS: [(&str, u16); COUNT] = [
    ("Chromatic", 0xFFF),
    ("Ionian (Maj)", 0xAB5),
    ("Dorian", 0x6AD),
    ("Phrygian", 0x5AB),
    ("Lydian", 0xAD5),
    ("Mixolydian", 0x6B5),
    ("Aeolian (Min)", 0x5AD),
    ("Locrian", 0x56B),
    ("Pentaton. Min", 0x4A9),
    ("Pentaton. Maj", 0x295),
    ("Melodic Minor", 0xAAD),
    ("Harmonic Min", 0x9AD),
    ("Whole Tone", 0x555),
    ("Blues", 0x4E9),
    ("Combo Minor", 0xDAD),
    ("Persian", 0x973),
    ("Iwato", 0x463),
    ("In-Sen", 0x4A3),
    ("Hirajoshi", 0x18D),
    ("Pelog", 0x18B),
    ("Phrygian Dom", 0x5B3),
    ("Whole-Half Dim", 0xB6D),
    ("Half-Whole Dim", 0x6DB),
    ("Spanish", 0x57B),
    ("Major Locrian", 0x575),
    ("Super Locrian", 0x55B),
    ("Dorian B2", 0x6AB),
    ("Lydian Aug", 0xB55),
    ("Lydian Dom", 0x6D5),
    ("Dbl Harm Maj", 0x9B3),
    ("Lydian #2 #6", 0xCD9),
    ("Ultraphrygian", 0x39B),
    ("Hungarian Min", 0x9CD),
    ("Oriental", 0x673),
    ("Ionian #2 #5", 0xB39),
    ("Locr. bb3 bb7", 0x367),
];

const fn build() -> [Scale; COUNT] {
    let mut out = [Scale::from_mask("", 0); COUNT];
    let mut i = 0;
    while i < COUNT {
        out[i] = Scale::from_mask(MASKS[i].0, MASKS[i].1);
        i += 1;
    }
    out
}

static LIST: [Scale; COUNT] = build();

/// Scale `i`; `None` past the end.
pub fn get(i: usize) -> Option<&'static Scale> {
    LIST.get(i)
}

/// Its place in the list; `None` if it is not one of them.
pub fn index_of(s: &Scale) -> Option<usize> {
    LIST.iter().position(|l| l == s)
}

/// The 12-bit mask of scale `i` (0 past the end).
pub fn mask(i: usize) -> u16 {
    MASKS.get(i).map_or(0, |m| m.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTES: [u8; COUNT] = [
        12, 7, 7, 7, 7, 7, 7, 7, 5, 5, 7, 7, 6, 6, 8, 7, 5, 5, 5, 5, 7, 8, 8, 8, 7, 7, 7, 7, 7, 7,
        7, 7, 7, 7, 7, 7,
    ];

    #[test]
    fn every_scale_is_well_formed() {
        for (i, s) in LIST.iter().enumerate() {
            assert!(!s.name.is_empty() && s.name.len() <= 14, "fits a message");
            assert_eq!(s.n, NOTES[i]);
            assert_eq!(s.iv[0], 0);
            assert!(s.notes().windows(2).all(|w| w[0] < w[1] && w[1] < 12));
            assert!(LIST[i + 1..].iter().all(|o| o.name != s.name));
        }
    }

    #[test]
    fn the_intervals_are_the_masks() {
        assert_eq!(
            (mask(1), mask(35), mask(0), mask(36)),
            (0xAB5, 0x367, 0xFFF, 0)
        );
        assert_eq!(get(1).unwrap().notes(), [0, 2, 4, 5, 7, 9, 11]);
        assert_eq!(get(2).unwrap().notes(), [0, 2, 3, 5, 7, 9, 10]);
        assert_eq!(get(8).unwrap().notes(), [0, 3, 5, 7, 10]);
        assert_eq!(get(35).unwrap().notes(), [0, 1, 2, 5, 6, 8, 9]);
        assert!(LIST.iter().enumerate().all(|(i, s)| s.mask() == mask(i)));
    }

    #[test]
    fn the_places_the_relative_pad_uses() {
        let name = |i| get(i).unwrap().name;
        assert_eq!(name(MAJOR), "Ionian (Maj)");
        assert_eq!(name(MINOR), "Aeolian (Min)");
        assert_eq!(name(MINOR_PENTATONIC), "Pentaton. Min");
        assert_eq!(name(MAJOR_PENTATONIC), "Pentaton. Maj");
        assert_eq!(name(HARMONIC_MINOR), "Harmonic Min");
        assert_eq!(name(MELODIC_MINOR), "Melodic Minor");
        assert_eq!(name(CHROMATIC), "Chromatic");
    }

    #[test]
    fn lookup() {
        assert!(get(COUNT).is_none());
        assert_eq!(index_of(get(5).unwrap()), Some(5));
        assert_eq!(index_of(get(COUNT - 1).unwrap()), Some(COUNT - 1));
        assert_eq!(index_of(&Scale::from_mask("Mine", 1)), None);
    }
}
