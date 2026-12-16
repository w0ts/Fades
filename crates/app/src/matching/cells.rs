//! The match columns of the track list: their texts and colours.

use eframe::egui::Color32;
use fades_formats::nml::{KeyNotation, MusicalKey};
use fades_library::matching::scores::{key_levels, shifted_key};
use fades_library::matching::{Cell, Factor, Wheel};

/// The colour of a column with nothing to compare.
pub const UNSCORED: Color32 = Color32::from_rgb(0x44, 0x44, 0x66);

/// The tempo column: the track's tempo, doubled or halved when played so,
/// and how far it lands from the playing track's.
pub fn tempo_text(bpm: Option<f64>, cell: &Cell, source: Option<f64>) -> String {
    let Some(bpm) = bpm.filter(|b| *b > 0.0) else {
        return String::new();
    };
    let suffix = match cell.factor {
        Factor::AsIs => "",
        Factor::Double => "×2",
        Factor::Half => "/2",
    };
    // Each part in a place of its own, so the column's parts line up: the
    // tempo in 3, the factor in 2, the gap right-aligned in 6 (whole
    // percents from 10 on, to stay in it).
    let gap = source.filter(|s| *s > 0.0).map_or_else(String::new, |src| {
        let pct = (cell.tempo - src) / src * 100.0;
        if pct.abs() < 9.95 {
            format!("{pct:+.1}%")
        } else {
            format!("{pct:+.0}%")
        }
    });
    format!("{bpm:>3.0}{suffix:<2}{gap:>6}")
        .trim_end()
        .to_owned()
}

/// Green to red by the tempo score.
pub fn tempo_colour(cell: &Cell, scored: bool) -> Color32 {
    if !scored {
        return UNSCORED;
    }
    match cell.tempo_score {
        s if s >= 80.0 => Color32::from_rgb(0x00, 0xe6, 0x76),
        s if s >= 55.0 => Color32::from_rgb(0xff, 0xb3, 0x00),
        _ => Color32::from_rgb(0xef, 0x53, 0x50),
    }
}

/// The key column: the key the track sounds in once shifted, the shift,
/// then how many places round the wheel it lands from the playing track's
/// (`~` when the mode differs).
pub fn key_text(key: Option<u8>, cell: &Cell, source: Option<u8>, notation: KeyNotation) -> String {
    let Some(key) = key.filter(|k| *k < 24) else {
        return String::new();
    };
    let sounding = shifted_key(key, cell.shift);
    let name = MusicalKey::from_value(sounding).map_or_else(String::new, |k| k.name(notation));
    let shift = if cell.shift == 0 {
        String::new()
    } else {
        format!("{:+}", cell.shift)
    };
    let gap = source
        .and_then(Wheel::of)
        .zip(Wheel::of(sounding))
        .map_or_else(String::new, |(s, c)| {
            let (steps, same) = s.gap(c);
            format!("{}{steps}", if same { "" } else { "~" })
        });
    // The key in 3, the shift in 2, the gap right-aligned in 3: the parts
    // line up down the column.
    format!("{name:<3}{shift:<2}{gap:>3}").trim_end().to_owned()
}

/// The key score's colour: the named levels, then a fade from red to grey.
pub fn key_colour(score: Option<f64>) -> Color32 {
    let Some(score) = score else {
        return UNSCORED;
    };
    let named = [
        (100.0, Color32::from_rgb(0x00, 0xe6, 0x76)),
        (90.0, Color32::from_rgb(0x76, 0xff, 0x03)),
        (75.0, Color32::from_rgb(0x00, 0xe5, 0xc0)),
        (50.0, Color32::from_rgb(0xff, 0xb3, 0x00)),
    ];
    if let Some((_, c)) = named.iter().find(|(level, _)| score >= *level) {
        return *c;
    }
    let rest: Vec<f64> = key_levels().into_iter().filter(|l| *l < 50.0).collect();
    let at = rest
        .iter()
        .position(|l| score >= *l)
        .unwrap_or(rest.len() - 1);
    let t = at as f32 / (rest.len() - 1).max(1) as f32;
    let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u8;
    Color32::from_rgb(mix(192, 74), mix(57, 74), mix(43, 85))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell() -> Cell {
        Cell {
            score: 87.6,
            tempo_score: 100.0,
            tempo: 128.0,
            factor: Factor::Double,
            key_score: 88.0,
            shift: -1,
        }
    }

    #[test]
    fn the_columns_read_like_the_list() {
        let c = cell();
        assert_eq!(tempo_text(Some(64.0), &c, Some(126.0)), " 64×2 +1.6%");
        let far = Cell {
            tempo: 140.0,
            ..cell()
        };
        assert_eq!(tempo_text(Some(70.0), &far, Some(126.0)), " 70×2  +11%");
        assert_eq!(tempo_text(Some(64.0), &c, None), " 64×2");
        let plain = Cell {
            factor: Factor::AsIs,
            ..cell()
        };
        assert_eq!(
            tempo_text(Some(129.0), &plain, Some(126.0))
                .chars()
                .position(|c| c == '%'),
            tempo_text(Some(64.0), &c, Some(126.0))
                .chars()
                .position(|c| c == '%'),
            "the gaps end in one place"
        );
        assert_eq!(tempo_text(None, &c, Some(126.0)), "");
        // C sharp minor (13) shifted down: C minor, whose relative E flat
        // major sits one place from A flat major (8).
        let text = key_text(Some(13), &c, Some(8), KeyNotation::Sharps);
        let c_minor = MusicalKey::from_value(12)
            .unwrap()
            .name(KeyNotation::Sharps);
        assert_eq!(text, format!("{c_minor:<3}-1 ~1"));
        let plain = Cell { shift: 0, ..c };
        let unshifted = key_text(Some(12), &plain, Some(8), KeyNotation::Sharps);
        assert_eq!(
            unshifted.chars().count(),
            text.chars().count(),
            "{unshifted:?} {text:?}"
        );
    }

    #[test]
    fn colours_follow_the_scores() {
        let mut c = cell();
        assert_eq!(tempo_colour(&c, true), Color32::from_rgb(0x00, 0xe6, 0x76));
        c.tempo_score = 60.0;
        assert_eq!(tempo_colour(&c, true), Color32::from_rgb(0xff, 0xb3, 0x00));
        assert_eq!(tempo_colour(&c, false), UNSCORED);
        assert_eq!(key_colour(Some(100.0)), Color32::from_rgb(0x00, 0xe6, 0x76));
        assert_eq!(key_colour(Some(40.0)), Color32::from_rgb(192, 57, 43));
        assert_eq!(key_colour(Some(6.0)), Color32::from_rgb(74, 74, 85));
        assert_eq!(key_colour(None), UNSCORED);
    }
}
