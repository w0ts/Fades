//! How a cue point looks wherever it shows (pads, waveform marks, the
//! browser's preview, the cue list): the words for its type, the label its
//! pad and row show, and the shape of its mark. Its colour is its type's,
//! a section start's its part's ([`colour`]).

use std::borrow::Cow;

use eframe::egui::Color32;
use fades_analysis::section_map::PartKind;
use fades_engine::CueKind;
use fades_library::CuePoint;

use crate::cue_list::CueList;
use crate::i18n::tr;
use crate::track_store::HotcueSet;

/// The types the cue menu offers, in its order. A grid marker shows as one,
/// but is never offered; nor are drops and breaks, which are kinds of
/// section now: cues of those types made before still show and keep them.
pub const OFFERED: [CueKind; 6] = [
    CueKind::Cue,
    CueKind::Loop,
    CueKind::Load,
    CueKind::FadeIn,
    CueKind::FadeOut,
    CueKind::Section,
];

/// The types shown but not offered: a cue that has one shows it first in
/// its menu.
pub fn only_shown(kind: CueKind) -> bool {
    matches!(kind, CueKind::Grid | CueKind::Drop | CueKind::Break)
}

/// The type's name, as the cue menu and the cue list give it.
pub fn type_name(kind: CueKind) -> &'static str {
    match kind {
        CueKind::Load => tr("Load point"),
        CueKind::Grid => tr("Grid marker"),
        kind => type_word(kind),
    }
}

/// The type in a word, as a pad shows a cue without a name.
pub fn type_word(kind: CueKind) -> &'static str {
    match kind {
        CueKind::Cue | CueKind::Other(_) => tr("Cue"),
        CueKind::Loop => tr("Loop"),
        CueKind::Load => tr("Load"),
        CueKind::FadeIn => tr("Fade in"),
        CueKind::FadeOut => tr("Fade out"),
        CueKind::Grid => tr("Grid"),
        CueKind::Drop => tr("Drop"),
        CueKind::Break => tr("Break"),
        CueKind::Section => tr("Section"),
    }
}

/// A cue's name as it shows: a section cue's stored name ("auto: Drop")
/// reads "Drop (auto)", any other name as it is.
pub fn shown_name(name: &str) -> Cow<'_, str> {
    match name.strip_prefix(crate::section_cues::PREFIX) {
        Some(rest) => Cow::Owned(format!("{rest} {}", tr("(auto)"))),
        None => Cow::Borrowed(name),
    }
}

/// A cue's colour wherever it shows (pads, marks, the cue list, the
/// controllers' pad lights): its type's (`theme::cue_type`); a section
/// start's is its part's, by its name, as the deck's sections show it
/// (`theme::section`).
pub fn colour(kind: CueKind, name: &str) -> Color32 {
    if kind == CueKind::Section {
        crate::theme::section(part_named(name))
    } else {
        crate::theme::cue_type(kind)
    }
}

/// [`colour`] as the controllers take it.
pub fn colour_rgb(kind: CueKind, name: &str) -> [u8; 3] {
    let [r, g, b, _] = colour(kind, name).to_array();
    [r, g, b]
}

/// The part a section cue's name stands for, a filled pad's "auto: " left
/// aside; `None` for a name of the user's own.
pub fn part_named(name: &str) -> Option<PartKind> {
    PartKind::from_key(
        name.strip_prefix(crate::section_cues::PREFIX)
            .unwrap_or(name),
    )
}

/// What a cue's pad and row say: its name, or its type's word when it has
/// none.
pub fn label(name: &str, kind: CueKind) -> Cow<'_, str> {
    if name.trim().is_empty() {
        Cow::Borrowed(type_word(kind))
    } else {
        shown_name(name)
    }
}

/// What hotcue pad `slot` (from 0) says: its number, then the cue's label
/// cut with "…" so the whole fits; the number alone while the pad is empty
/// or when not even a letter of the label fits.
pub fn pad_label(slot: usize, cue: Option<(&str, CueKind)>, fits: impl Fn(&str) -> bool) -> String {
    let number = (slot + 1).to_string();
    let Some((name, kind)) = cue else {
        return number;
    };
    let with = |text: &str| format!("{number} {text}");
    let text = crop(&label(name, kind), |text| fits(&with(text)));
    if text.is_empty() { number } else { with(&text) }
}

/// The pad a cue is on, as the cue list's column shows it: "1" to "8", a
/// dash for a memory cue.
pub fn pad_column(hotcue: Option<u8>) -> String {
    hotcue.map_or_else(
        || "–".to_owned(),
        |slot| (usize::from(slot) + 1).to_string(),
    )
}

const ELLIPSIS: char = '…';

/// `text` as long as `fits` allows: whole when it fits, else its longest
/// beginning followed by "…", else its first letter, else nothing.
pub fn crop(text: &str, fits: impl Fn(&str) -> bool) -> String {
    if fits(text) {
        return text.to_owned();
    }
    let ends: Vec<usize> = text.char_indices().map(|(i, _)| i).skip(1).collect();
    for &end in ends.iter().rev() {
        let cut = format!("{}{ELLIPSIS}", text[..end].trim_end());
        if fits(&cut) {
            return cut;
        }
    }
    let first: String = text.chars().take(1).collect();
    if fits(&first) { first } else { String::new() }
}

/// The shape of a cue's tag on the waveforms: what each type looks like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// A square flag.
    Flag,
    /// The flag, and a band over the loop's length.
    Loop,
    /// A triangle pointing on: where the track starts on loading.
    Load,
    /// A ramp rising to the right.
    FadeIn,
    /// A ramp falling to the right.
    FadeOut,
    /// The flag, in the neutral colour of the grid.
    Grid,
    /// A triangle pointing down: the bass drops in.
    Drop,
    /// A step, wider at its foot: a part of the track starts.
    Section,
    /// A diamond: the bass steps out.
    Break,
}

pub fn shape(kind: CueKind) -> Shape {
    match kind {
        CueKind::Cue | CueKind::Other(_) => Shape::Flag,
        CueKind::Section => Shape::Section,
        CueKind::Loop => Shape::Loop,
        CueKind::Load => Shape::Load,
        CueKind::FadeIn => Shape::FadeIn,
        CueKind::FadeOut => Shape::FadeOut,
        CueKind::Grid => Shape::Grid,
        CueKind::Drop => Shape::Drop,
        CueKind::Break => Shape::Break,
    }
}

/// One cue point's mark on a deck's waveforms.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    /// The cue in the deck's list, for its menu.
    pub id: Option<u32>,
    pub start_s: f64,
    /// A loop's length; 0 for the other types.
    pub len_s: f64,
    pub kind: CueKind,
    /// The hotcue pad it is on (from 0); `None` for a memory cue.
    pub pad: Option<usize>,
    pub name: String,
}

/// The marks of a deck, left to right: its hotcues as the deck plays them,
/// with their names from the deck's cue list, and the list's memory cues.
pub fn marks(list: Option<&CueList>, hotcues: &HotcueSet) -> Vec<Mark> {
    let mut marks: Vec<Mark> = hotcues
        .iter()
        .enumerate()
        .filter_map(|(slot, h)| {
            let h = h.as_ref()?;
            let listed = list.and_then(|l| l.on_slot(slot));
            Some(Mark {
                id: listed.map(|(id, _)| id),
                start_s: h.start_s,
                len_s: h.loop_s.unwrap_or(0.0),
                kind: h.kind,
                pad: Some(slot),
                name: listed.map_or_else(String::new, |(_, c)| c.name.clone()),
            })
        })
        .collect();
    let memory = list.into_iter().flat_map(CueList::entries);
    let shown = |c: &CuePoint| c.hotcue.is_none() && c.kind != CuePoint::NO_SECTION;
    marks.extend(memory.filter(|(_, c)| shown(c)).map(|(id, c)| {
        let kind = CueKind::from(c.kind);
        Mark {
            id: Some(id),
            start_s: c.start_s,
            len_s: if kind == CueKind::Loop { c.len_s } else { 0.0 },
            kind,
            pad: None,
            name: c.name.clone(),
        }
    }));
    marks.sort_by(|a, b| a.start_s.total_cmp(&b.start_s));
    marks
}

/// The marks apart from the section starts off the pads, which show as
/// sections; a section start on a pad keeps its numbered tag.
pub fn without_sections(marks: Vec<Mark>) -> Vec<Mark> {
    marks
        .into_iter()
        .filter(|m| m.kind != CueKind::Section || m.pad.is_some())
        .collect()
}

/// The room for each mark's name on a waveform: it starts `start` past
/// the mark's line and stops `gap` before the next mark's line (or
/// `right`). `xs` are the marks' lines, left to right.
pub fn name_rooms(xs: &[f32], right: f32, (start, gap): (f32, f32)) -> Vec<f32> {
    xs.iter()
        .enumerate()
        .map(|(i, &x)| {
            let next = xs.get(i + 1).copied().unwrap_or(right).min(right);
            (next - x - start - gap).max(0.0)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fades_engine::HotcuePoint;
    use fades_library::CuePoint;

    fn cue(kind: i32, start_s: f64, hotcue: Option<u8>, name: &str) -> CuePoint {
        CuePoint {
            kind,
            name: name.into(),
            start_s,
            len_s: if kind == CuePoint::LOOP { 2.0 } else { 0.0 },
            hotcue,
            display_order: 0,
            repeats: -1,
            color: None,
        }
    }

    #[test]
    fn a_cue_without_a_name_shows_its_type() {
        assert_eq!(label("Drop", CueKind::Loop), "Drop");
        assert_eq!(label("", CueKind::Cue), "Cue");
        assert_eq!(label("  ", CueKind::FadeIn), "Fade in");
        assert_eq!(label("", CueKind::FadeOut), "Fade out");
        assert_eq!(label("", CueKind::Load), "Load");
        assert_eq!(label("", CueKind::Loop), "Loop");
        assert_eq!(label("", CueKind::Other(7)), "Cue");
        assert_eq!(type_name(CueKind::Load), "Load point");
        assert_eq!(type_name(CueKind::Grid), "Grid marker");
        assert_eq!(type_name(CueKind::FadeIn), "Fade in");
        for kind in [CueKind::Grid, CueKind::Drop, CueKind::Break] {
            assert!(!OFFERED.contains(&kind), "shown, never offered");
            assert!(only_shown(kind));
        }
        assert!(OFFERED.iter().all(|&k| !only_shown(k)));
        assert_eq!(pad_column(Some(0)), "1");
        assert_eq!(pad_column(Some(7)), "8");
        assert_eq!(pad_column(None), "–");
    }

    #[test]
    fn a_long_label_is_cut_to_the_room_with_an_ellipsis() {
        let up_to = |n: usize| move |s: &str| s.chars().count() <= n;
        assert_eq!(crop("Drop", up_to(8)), "Drop");
        assert_eq!(crop("Breakdown", up_to(5)), "Brea…");
        assert_eq!(crop("Big drop", up_to(5)), "Big…", "no space before the …");
        assert_eq!(crop("Ébène", up_to(3)), "Éb…", "letters, not bytes");
        assert_eq!(crop("Breakdown", up_to(1)), "B");
        assert_eq!(crop("Breakdown", up_to(0)), "");
    }

    #[test]
    fn a_pad_shows_its_number_then_the_cue_cut_to_fit() {
        let up_to = |n: usize| move |s: &str| s.chars().count() <= n;
        let named = Some(("auto: Break", CueKind::Break));
        assert_eq!(pad_label(0, named, up_to(20)), "1 Break (auto)");
        assert_eq!(pad_label(0, named, up_to(7)), "1 Brea…", "the number stays");
        assert_eq!(pad_label(7, Some(("", CueKind::Loop)), up_to(20)), "8 Loop");
        assert_eq!(pad_label(2, Some(("", CueKind::Drop)), up_to(20)), "3 Drop");
        assert_eq!(pad_label(0, named, up_to(3)), "1 B");
        assert_eq!(pad_label(0, named, up_to(1)), "1", "only the number fits");
        assert_eq!(pad_label(4, None, up_to(20)), "5", "an empty pad");
    }

    #[test]
    fn a_section_cue_reads_with_auto_after_its_name() {
        assert_eq!(shown_name("auto: Drop"), "Drop (auto)");
        assert_eq!(shown_name("Intro"), "Intro");
        assert_eq!(label("auto: Break", CueKind::Break), "Break (auto)");
        assert_eq!(label("", CueKind::Break), "Break");
        assert_eq!(type_name(CueKind::Drop), "Drop");
    }

    #[test]
    fn a_section_start_takes_its_part_s_colour_and_the_rest_their_type_s() {
        use crate::theme;
        assert_eq!(
            colour(CueKind::Section, "auto: Build"),
            theme::section(Some(PartKind::Build))
        );
        assert_eq!(
            colour(CueKind::Section, "Intro"),
            theme::section(Some(PartKind::Intro))
        );
        assert_eq!(colour(CueKind::Section, "Horns"), theme::SECTION_TYPE);
        assert_eq!(colour(CueKind::Drop, "auto: Drop"), theme::DROP_TYPE);
        assert_eq!(colour(CueKind::Loop, "Intro"), theme::LOOP_TYPE);
        assert_eq!(
            colour_rgb(CueKind::Cue, ""),
            theme::cue_type_rgb(CueKind::Cue)
        );
        assert_eq!(part_named("auto: Outro"), Some(PartKind::Outro));
        assert_eq!(part_named("Auto: Outro"), None);
    }

    #[test]
    fn each_type_has_a_shape_of_its_own() {
        let shapes: Vec<Shape> = OFFERED.iter().map(|&k| shape(k)).collect();
        assert_eq!(
            shapes,
            [
                Shape::Flag,
                Shape::Loop,
                Shape::Load,
                Shape::FadeIn,
                Shape::FadeOut,
                Shape::Section
            ]
        );
        assert_eq!(shape(CueKind::Drop), Shape::Drop, "still shown");
        assert_eq!(shape(CueKind::Break), Shape::Break);
        assert_eq!(shape(CueKind::Grid), Shape::Grid);
    }

    #[test]
    fn marks_take_the_deck_s_hotcues_with_the_list_s_names_and_its_memory_cues() {
        let list = CueList::new(&[
            cue(CuePoint::LOOP, 4.0, Some(1), "Drop"),
            cue(CuePoint::FADE_OUT, 9.0, None, "End"),
            cue(CuePoint::CUE, 1.0, Some(0), ""),
        ]);
        let mut hotcues = list.hotcues();
        // A hotcue the deck holds and the list does not have yet.
        hotcues[5] = Some(HotcuePoint {
            start_s: 6.0,
            kind: CueKind::Load,
            loop_s: None,
        });
        let marks = marks(Some(&list), &hotcues);
        let seen: Vec<_> = marks
            .iter()
            .map(|m| (m.start_s, m.kind, m.pad, m.name.as_str(), m.len_s))
            .collect();
        assert_eq!(
            seen,
            [
                (1.0, CueKind::Cue, Some(0), "", 0.0),
                (4.0, CueKind::Loop, Some(1), "Drop", 2.0),
                (6.0, CueKind::Load, Some(5), "", 0.0),
                (9.0, CueKind::FadeOut, None, "End", 0.0),
            ]
        );
        assert!(marks[1].id.is_some() && marks[3].id.is_some());
        assert_eq!(marks[2].id, None, "not in the list");
        assert_eq!(super::marks(None, &hotcues).len(), 3, "no list");
    }

    #[test]
    fn section_starts_show_as_marks_only_on_a_pad() {
        let list = CueList::new(&[
            cue(CuePoint::SECTION, 2.0, None, "Intro"),
            cue(CuePoint::SECTION, 4.0, Some(0), "auto: Drop"),
            cue(CuePoint::CUE, 6.0, None, ""),
        ]);
        let shown: Vec<f64> = without_sections(marks(Some(&list), &list.hotcues()))
            .iter()
            .map(|m| m.start_s)
            .collect();
        assert_eq!(shown, [4.0, 6.0]);
    }

    #[test]
    fn a_name_has_the_room_up_to_the_next_mark() {
        let room = |xs: &[f32]| name_rooms(xs, 100.0, (14.0, 3.0));
        assert_eq!(room(&[10.0, 50.0, 95.0]), [23.0, 28.0, 0.0]);
        assert_eq!(room(&[10.0, 12.0]), [0.0, 71.0], "marks side by side");
        assert_eq!(room(&[]), Vec::<f32>::new());
    }
}
