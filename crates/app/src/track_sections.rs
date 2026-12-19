//! Track sections on the app's side: the section map of a track (intro,
//! groove, drop…) as the decks show it.
//!
//! The analysis finds a map (`fades_analysis::section_map`) and the library
//! keeps it with the track's automatic cues (kind [`SECTION`], the part's
//! word as the name). The user's sections are kept one by one, among the
//! track's cues:
//! - a section the user moved, renamed or added is a cue of type Section
//!   (`CueKind::Section`), named after its kind; a found section within a
//!   bar of it yields to it;
//! - a found section the user removed (or moved away) leaves a hidden mark
//!   (`CuePoint::NO_SECTION`) where it was, which keeps a found section
//!   within a bar of it hidden ([`left_behind`]).
//!
//! Every other section follows the analysis, also when the track is looked
//! at again (with its stems, once it has them). The names are free: a word
//! of [`PartKind`] takes that kind's colour, any other name the plain
//! section colour.
//!
//! The rules here are pure; the drawing is in `deck_view/sections.rs`.

use fades_analysis::section_map::{self, PartKind, Placed};
use fades_decode::Track;
use fades_engine::CueKind;
use fades_formats::tempo::{Beats, TempoMap};
use fades_library::CuePoint;
use fades_library::automatic_cues::{AutomaticCue, AutomaticCues};

use crate::cue_list::CueList;
use crate::i18n::tr;

pub use fades_library::automatic_cues::SECTION;

/// A section map as the analysis found it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FoundMap {
    pub parts: Vec<Placed>,
    /// Found from the track's stems (the finer map), not from the mix.
    pub from_stems: bool,
}

/// What a stored section's strength says: found from stems (2) or from
/// the mix (0, also every map kept before this was told apart). 1 is a map
/// found from stems while the bass stem alone was taken for the low end
/// (wrong on tracks whose low end is in the drums stem): looked for again.
const FROM_STEMS: f32 = 2.0;
/// The least strength of a map found from stems under today's rules:
/// between the earlier mark and [`FROM_STEMS`].
const FROM_STEMS_LEAST: f32 = 1.5;

/// The section map of a decoded track on `map`: from its four stems when
/// given (drums, bass, other, vocals), else from the mix.
pub fn find(mix: &Track, stems: Option<&[Track]>, map: &TempoMap) -> FoundMap {
    let bars = section_map::bar_starts(map, mix.duration_s());
    let from_stems = stems.and_then(|s| section_map::from_stems(s, &bars));
    let found_from_stems = from_stems.is_some();
    let levels = from_stems.unwrap_or_else(|| section_map::from_mix(mix, &bars));
    FoundMap {
        parts: section_map::place(&section_map::parts(&levels), &bars),
        from_stems: found_from_stems,
    }
}

/// A found map as the library keeps it, among the automatic cues: the
/// strength says whether it came from stems.
pub fn to_store(found: &FoundMap) -> Vec<AutomaticCue> {
    let strength = if found.from_stems { FROM_STEMS } else { 0.0 };
    found
        .parts
        .iter()
        .map(|p| AutomaticCue {
            start_s: p.start_s,
            kind: SECTION.into(),
            name: Some(p.kind.key().into()),
            strength,
        })
        .collect()
}

/// Whether the stored map in `cues` was found from stems, under today's
/// rules.
pub fn map_from_stems(cues: &[AutomaticCue]) -> bool {
    cues.iter()
        .any(|c| is_section(c) && c.strength >= FROM_STEMS_LEAST)
}

/// `stored` with `found` as its section map in place of any it had; the
/// drops and breaks stay as they are.
pub fn with_map(stored: AutomaticCues, found: &FoundMap) -> AutomaticCues {
    let cues = stored
        .cues
        .into_iter()
        .filter(|c| !is_section(c))
        .chain(to_store(found))
        .collect();
    AutomaticCues { cues, ..stored }
}

/// Whether stored automatic cues hold a section map.
pub fn has_map(found: &AutomaticCues) -> bool {
    found.cues.iter().any(is_section)
}

/// Whether an automatic cue is a section start rather than a drop or a
/// break marker.
pub fn is_section(cue: &AutomaticCue) -> bool {
    cue.kind == SECTION
}

/// A kind's word, as a section's marker and a new section cue's name say
/// it.
pub fn word(kind: PartKind) -> &'static str {
    match kind {
        PartKind::Intro => tr("Intro"),
        PartKind::Groove => tr("Groove"),
        PartKind::Build => tr("Build"),
        PartKind::Drop => tr("Drop"),
        PartKind::Down => tr("Down"),
        PartKind::Break => tr("Break"),
        PartKind::Vocal => tr("Vocal"),
        PartKind::Chorus => tr("Chorus"),
        PartKind::Bridge => tr("Bridge"),
        PartKind::Outro => tr("Outro"),
    }
}

/// One section start as a deck shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub start_s: f64,
    /// What it shows: the kind's word, or the name the user gave it.
    pub name: String,
    /// The kind behind the name, for its colour; `None` for a name of the
    /// user's own.
    pub kind: Option<PartKind>,
    /// Its section cue in the deck's list; `None` for one the analysis
    /// found.
    pub cue: Option<u32>,
}

/// Whether `cue` is a section of the user's own: a section cue, but not
/// one of the pads the app filled from the map (`section_cues::is_auto`),
/// which only mirror it.
fn is_own_section(cue: &CuePoint) -> bool {
    cue.kind == CuePoint::SECTION && !crate::section_cues::is_auto(cue)
}

/// The section starts of a track, in time order: its section cues, and the
/// sections the analysis found (`found`) that are not within `near_s` of a
/// section cue or of a removed section's mark.
pub fn starts(list: Option<&CueList>, found: &[AutomaticCue], near_s: f64) -> Vec<Section> {
    let cues: Vec<(u32, &CuePoint)> = list.into_iter().flat_map(CueList::entries).collect();
    let taken: Vec<f64> = cues
        .iter()
        .filter(|(_, c)| is_own_section(c) || c.kind == CuePoint::NO_SECTION)
        .map(|(_, c)| c.start_s)
        .collect();
    let own = cues
        .iter()
        .filter(|(_, c)| is_own_section(c))
        .map(|&(id, c)| {
            let name = if c.name.trim().is_empty() {
                tr("Section").to_owned()
            } else {
                c.name.trim().to_owned()
            };
            Section {
                start_s: c.start_s,
                kind: PartKind::from_key(&name),
                name,
                cue: Some(id),
            }
        });
    let analysis =
        found_sections(found).filter(|s| !taken.iter().any(|&t| (t - s.start_s).abs() < near_s));
    let mut starts: Vec<Section> = own.chain(analysis).collect();
    starts.sort_by(|a, b| a.start_s.total_cmp(&b.start_s));
    starts
}

/// The kind `section` (one of [`starts`]) stands for: its own, else, for
/// a section of the user's with a name of its own, the kind of the found
/// section it hides (one within `near_s`); `None` when it hides none.
pub fn standing_for(section: &Section, found: &[AutomaticCue], near_s: f64) -> Option<PartKind> {
    section.kind.or_else(|| {
        section.cue?;
        found_sections(found)
            .find(|f| (f.start_s - section.start_s).abs() < near_s)
            .and_then(|f| f.kind)
    })
}

/// Where the music changes for the automatic transition, with the kind each
/// section stands for ([`standing_for`]): `sections` (of [`starts`]) without
/// the found ones that go on with the kind of the found one before them.
/// Those are changes to see and to jump to; the transition plans across them.
pub fn changes(
    sections: &[Section],
    found: &[AutomaticCue],
    near_s: f64,
) -> Vec<(f64, Option<PartKind>)> {
    let mut map: Vec<Section> = found_sections(found).collect();
    map.sort_by(|a, b| a.start_s.total_cmp(&b.start_s));
    let goes_on: Vec<f64> = map
        .windows(2)
        .filter(|w| w[0].kind == w[1].kind)
        .map(|w| w[1].start_s)
        .collect();
    sections
        .iter()
        .filter(|s| s.cue.is_some() || !goes_on.contains(&s.start_s))
        .map(|s| (s.start_s, standing_for(s, found, near_s)))
        .collect()
}

/// The sections of the analysis's map, as found.
fn found_sections(found: &[AutomaticCue]) -> impl Iterator<Item = Section> + '_ {
    found.iter().filter(|c| is_section(c)).filter_map(|c| {
        let kind = PartKind::from_key(c.name.as_deref()?)?;
        Some(Section {
            start_s: c.start_s,
            name: word(kind).to_owned(),
            kind: Some(kind),
            cue: None,
        })
    })
}

/// The section cue a found section becomes when the user opens its menu:
/// the same start and name. It stays only if the user edits it.
pub fn as_cue(section: &Section) -> CuePoint {
    section_cue(section.start_s, &section.name)
}

/// The section cue at `start_s` named `name`.
fn section_cue(start_s: f64, name: &str) -> CuePoint {
    CuePoint {
        kind: CuePoint::SECTION,
        name: name.to_owned(),
        start_s,
        len_s: 0.0,
        hotcue: None,
        display_order: 0,
        repeats: -1,
        color: None,
    }
}

/// The mark a section edit leaves behind: when `edit` takes the section
/// cue `cue` away from a found section (deletes it, moves it more than
/// `near_s` away, or makes it another type), the mark that keeps that found
/// section hidden; none when `cues` (the track's cues) already hold one
/// there, nor for a pad filled from the map.
pub fn left_behind(
    cue: &CuePoint,
    edit: &crate::cue_list::CueEdit,
    found: &[AutomaticCue],
    (cues, near_s): (&[CuePoint], f64),
) -> Option<CuePoint> {
    use crate::cue_list::CueEdit;
    let near = |a: f64, b: f64| (a - b).abs() < near_s;
    let leaves = is_own_section(cue)
        && match edit {
            CueEdit::Delete => true,
            CueEdit::MoveTo(to) => !near(*to, cue.start_s),
            CueEdit::Type(kind) => *kind != CueKind::Section,
            CueEdit::Rename(_)
            | CueEdit::Pad(_)
            | CueEdit::MovePad(_)
            | CueEdit::RestoreSections => false,
        };
    if !leaves {
        return None;
    }
    let there = found_sections(found).find(|s| near(s.start_s, cue.start_s))?;
    let marked = cues
        .iter()
        .any(|c| c.kind == CuePoint::NO_SECTION && near(c.start_s, there.start_s));
    (!marked).then(|| CuePoint {
        kind: CuePoint::NO_SECTION,
        ..section_cue(there.start_s, "")
    })
}

/// The beats of the reach of a user's section and of a removed mark: a
/// found section closer than this yields to them.
const REACH_BEATS: f64 = 4.0;

/// How near a found section must be to one of the user's (or to a removed
/// mark) to yield to it: one bar of `beat_s` seconds.
pub fn near_s(beat_s: f64) -> f64 {
    REACH_BEATS * beat_s
}

/// The section `t` falls in: the last that starts at or before it (the
/// first for a time before every start).
pub fn index_at(starts: &[Section], t: f64) -> Option<usize> {
    if starts.is_empty() {
        return None;
    }
    Some(
        starts
            .partition_point(|s| s.start_s <= t + 1e-6)
            .saturating_sub(1),
    )
}

/// A bar line's number within its section: 1 for the section's first bar.
pub fn bar_number(grid: &impl Beats, section_start_s: f64, t: f64) -> i64 {
    let beats = grid.beat_at(t) - grid.beat_at(section_start_s);
    (beats / 4.0 + 1e-6).floor() as i64 + 1
}

/// Each section's span on a track of `end_s` seconds: the first from the
/// track's start.
pub fn spans(starts: &[Section], end_s: f64) -> Vec<(f64, f64)> {
    starts
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let from = if i == 0 { 0.0 } else { s.start_s };
            let to = starts.get(i + 1).map_or(end_s, |n| n.start_s);
            (from, to.max(from))
        })
        .collect()
}

#[cfg(test)]
mod real_data;
#[cfg(test)]
mod tests;
