//! A track's structure as the automatic transition reads it: its section
//! map (the section starts the deck shows, the user's edits included),
//! where its sound starts and where its music ends (a faded tail counts as
//! outro). Everything is in bars on the track's own grid: bar `b` starts at
//! beat `4 b`.
//!
//! What counts is whether the bass plays in a section ([`bass`]): full
//! parts have it, the others do not. A section of the user's with a name
//! of its own has no kind; the app gives it the kind of the found section
//! it hides when there is one (`track_sections::standing_for`). Without
//! one its bass is unknown: it is a section change (the room before the
//! landing ends there, and a map ending on it lands there), but never the
//! incoming track's drop nor the place the outgoing one's bass goes out.
//!
//! Pure rules; `app/automation/shapes.rs` reads them off the decks.

use fades_analysis::section_map::PartKind;

/// The transition starts on phrases of this many bars from the grid's
/// first beat when it cannot start where it is planned.
pub const PHRASE_BARS: f64 = 8.0;
/// The track's loud level: the bar level this share of bars stay under.
const LOUD_RANK: f64 = 0.75;
/// The music ends after the last bar at or above this share of the loud
/// level.
const END_SHARE: f32 = 0.5;
/// The sound starts at the first bar at or above this share of it.
const SOUND_SHARE: f32 = 0.25;
/// Two bar positions closer than this are the same.
const SAME_BAR: f64 = 1e-6;

/// Whether the bass plays in a section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bass {
    In,
    Out,
    /// A section of the user's named after no kind, hiding no found one.
    Unknown,
}

/// The bass of a section of `kind`: in for the full parts (groove, drop,
/// vocal, chorus, bridge), out for the others (intro, build, down, break,
/// outro), unknown without a kind.
pub fn bass(kind: Option<PartKind>) -> Bass {
    match kind {
        Some(
            PartKind::Groove
            | PartKind::Drop
            | PartKind::Vocal
            | PartKind::Chorus
            | PartKind::Bridge,
        ) => Bass::In,
        Some(
            PartKind::Intro | PartKind::Build | PartKind::Down | PartKind::Break | PartKind::Outro,
        ) => Bass::Out,
        None => Bass::Unknown,
    }
}

/// One section start, in bars, with the kind it stands for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Start {
    pub bar: f64,
    pub kind: Option<PartKind>,
}

impl Start {
    pub fn bass(self) -> Bass {
        bass(self.kind)
    }
}

/// A track's structure.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Shape {
    /// The section starts between the first sound and the music's end, on
    /// their bars, in time order.
    pub changes: Vec<Start>,
    /// The section under way at the first sound has the bass: no intro.
    pub bass_from_sound: bool,
    /// The first bar with sound.
    pub first_sound: f64,
    /// Where the music ends: after its last loud bar.
    pub music_end: f64,
    /// Where the audio ends.
    pub end: f64,
}

/// The incoming track's intro: from its first sound to its first section
/// with the bass.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Intro {
    pub from: f64,
    pub drop: f64,
}

impl Intro {
    pub fn bars(self) -> f64 {
        self.drop - self.from
    }
}

/// Where the outgoing track hands over: the incoming's first drop lands on
/// `bar`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Landing {
    pub bar: f64,
    /// Its bass is out from `bar`.
    pub bassless: bool,
    /// The section change before the landing: the transition fits after it.
    pub room_from: f64,
    pub why: &'static str,
}

impl Landing {
    pub fn room(self) -> f64 {
        self.bar - self.room_from
    }
}

impl Shape {
    /// The structure from the section starts, the peak level of each bar
    /// from bar 0, and the bar where the audio ends. A start is taken on
    /// its nearest bar; of two on the same bar the later one wins.
    pub fn new(starts: &[Start], levels: &[f32], end: f64) -> Self {
        let first_sound = first_sound(levels);
        let music_end = music_end(levels, end);
        let mut starts: Vec<Start> = starts
            .iter()
            .filter(|s| s.bar.is_finite())
            .copied()
            .collect();
        starts.sort_by(|a, b| a.bar.total_cmp(&b.bar));
        let starts = starts.into_iter().map(|s| Start {
            bar: s.bar.round(),
            kind: s.kind,
        });
        let (before, after): (Vec<Start>, Vec<Start>) =
            starts.partition(|s| s.bar <= first_sound + SAME_BAR);
        let bass_from_sound = before.last().is_some_and(|s| s.bass() == Bass::In);
        let mut changes: Vec<Start> = Vec::new();
        for s in after.into_iter().filter(|s| s.bar < music_end - SAME_BAR) {
            match changes.last_mut() {
                Some(last) if (last.bar - s.bar).abs() < SAME_BAR => *last = s,
                _ => changes.push(s),
            }
        }
        Self {
            changes,
            bass_from_sound,
            first_sound,
            music_end,
            end,
        }
    }

    /// From the first sound to the first section with the bass, when the
    /// bass is not there from the first sound.
    pub fn intro(&self) -> Option<Intro> {
        if self.bass_from_sound {
            return None;
        }
        let drop = self.changes.iter().find(|c| c.bass() == Bass::In)?;
        Some(Intro {
            from: self.first_sound,
            drop: drop.bar,
        })
        .filter(|i| i.bars() > 0.0)
    }

    /// The landing point: the start of its last section when the bass is
    /// out there (down, break, outro…); else the start of its outro; else
    /// the start of its last section when its bass is unknown; else, the
    /// bass playing to the end, the end of its music. `None` without a
    /// section change.
    pub fn landing(&self) -> Option<Landing> {
        let last = self.changes.last()?;
        let outro = self
            .changes
            .iter()
            .rev()
            .find(|c| c.kind == Some(PartKind::Outro));
        let (bar, bassless, why) = match (last.bass(), outro) {
            (Bass::Out, _) if last.kind == Some(PartKind::Outro) => {
                (last.bar, true, "lands on its outro")
            }
            (Bass::Out, _) => (last.bar, true, "lands where its bass goes out"),
            (_, Some(outro)) => (outro.bar, true, "lands on its outro"),
            (Bass::Unknown, None) => (last.bar, false, "lands on its last section change"),
            (Bass::In, None) => (self.music_end, false, "lands where its music ends"),
        };
        let room_from = self
            .changes
            .iter()
            .rev()
            .find(|c| c.bar < bar - SAME_BAR)
            .map_or(self.first_sound, |c| c.bar);
        Some(Landing {
            bar,
            bassless,
            room_from,
            why,
        })
        .filter(|l| l.room() > 0.0)
    }
}

/// The level most bars of the track reach.
fn loud_level(levels: &[f32]) -> f32 {
    let mut sorted: Vec<f32> = levels.iter().copied().filter(|l| l.is_finite()).collect();
    if sorted.is_empty() {
        return 0.0;
    }
    sorted.sort_by(f32::total_cmp);
    let rank = ((sorted.len() - 1) as f64 * LOUD_RANK).round() as usize;
    sorted[rank]
}

/// The bar after the last one at or above half the loud level; `end`
/// without levels.
pub fn music_end(levels: &[f32], end: f64) -> f64 {
    let loud = loud_level(levels);
    if loud <= 0.0 {
        return end;
    }
    levels
        .iter()
        .rposition(|&l| l >= loud * END_SHARE)
        .map_or(end, |i| (i as f64 + 1.0).min(end))
}

/// The first bar with sound; bar 0 without levels.
pub fn first_sound(levels: &[f32]) -> f64 {
    let loud = loud_level(levels);
    if loud <= 0.0 {
        return 0.0;
    }
    levels
        .iter()
        .position(|&l| l >= loud * SOUND_SHARE)
        .map_or(0.0, |i| i as f64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use PartKind::{Break, Build, Down, Drop, Groove, Intro as In, Outro};

    fn map(at: &[(f64, Option<PartKind>)]) -> Vec<Start> {
        at.iter().map(|&(bar, kind)| Start { bar, kind }).collect()
    }

    fn flat(bars: usize) -> Vec<f32> {
        vec![0.8; bars]
    }

    fn shape(at: &[(f64, Option<PartKind>)]) -> Shape {
        Shape::new(&map(at), &flat(128), 128.0)
    }

    #[test]
    fn full_parts_have_the_bass_the_others_not_and_a_free_name_is_unknown() {
        for kind in [
            Groove,
            Drop,
            PartKind::Vocal,
            PartKind::Chorus,
            PartKind::Bridge,
        ] {
            assert_eq!(bass(Some(kind)), Bass::In, "{kind:?}");
        }
        for kind in [In, Build, Down, Break, Outro] {
            assert_eq!(bass(Some(kind)), Bass::Out, "{kind:?}");
        }
        assert_eq!(bass(None), Bass::Unknown);
    }

    #[test]
    fn a_faded_tail_ends_the_music_earlier() {
        let mut levels = flat(100);
        for (i, l) in levels.iter_mut().enumerate().skip(90) {
            *l = 0.8 * (1.0 - (i - 89) as f32 / 10.0);
        }
        // Bar 94 is at 0.4 (half of 0.8), bar 95 under it.
        assert!((music_end(&levels, 100.0) - 95.0).abs() < 1e-9);
        assert!((music_end(&flat(100), 100.0) - 100.0).abs() < 1e-9);
        assert!((music_end(&[], 64.0) - 64.0).abs() < 1e-9, "no levels");
        assert!((music_end(&[0.0; 10], 10.0) - 10.0).abs() < 1e-9, "silence");
    }

    #[test]
    fn the_sound_starts_at_the_first_bar_with_a_quarter_of_the_loud_level() {
        let mut levels = flat(64);
        levels[0] = 0.0;
        levels[1] = 0.1;
        assert!((first_sound(&levels) - 2.0).abs() < 1e-9);
        assert!(first_sound(&[]).abs() < 1e-9);
    }

    #[test]
    fn starts_go_on_their_bar_and_those_outside_the_music_do_not_count() {
        let s = shape(&[
            (0.0, Some(In)),
            (32.4, Some(Drop)),
            (33.0, None),
            (130.0, Some(Outro)),
        ]);
        assert_eq!(
            s.changes,
            map(&[(32.0, Some(Drop)), (33.0, None)]),
            "never moved to a phrase line: the bars the deck shows"
        );
        assert_eq!(s.intro().map(Intro::bars), Some(32.0));
        let same_bar = shape(&[(16.2, Some(Build)), (15.9, Some(Drop))]);
        assert_eq!(same_bar.changes, map(&[(16.0, Some(Build))]), "the later");
    }

    #[test]
    fn the_intro_runs_to_the_first_part_with_the_bass() {
        let s = shape(&[
            (0.0, Some(In)),
            (8.0, None),
            (16.0, Some(Build)),
            (24.0, Some(Groove)),
        ]);
        let intro = s.intro().unwrap();
        assert!((intro.from - 0.0).abs() < 1e-9 && (intro.drop - 24.0).abs() < 1e-9);
        let mut levels = flat(128);
        levels[..4].fill(0.0);
        let late = Shape::new(&map(&[(0.0, Some(In)), (16.0, Some(Drop))]), &levels, 128.0);
        assert_eq!(late.intro().map(Intro::bars), Some(12.0), "from the sound");
        let straight_in = shape(&[(0.0, Some(Groove)), (32.0, Some(Down)), (48.0, Some(Drop))]);
        assert_eq!(straight_in.intro(), None, "the bass from the first bar");
    }

    #[test]
    fn a_track_ending_without_its_bass_lands_where_it_goes_out() {
        let down = shape(&[
            (0.0, Some(In)),
            (16.0, Some(Drop)),
            (64.0, Some(Down)),
            (80.0, Some(Drop)),
            (112.0, Some(Break)),
        ]);
        let l = down.landing().unwrap();
        assert!(l.bassless && (l.bar - 112.0).abs() < 1e-9, "{l:?}");
        assert!((l.room() - 32.0).abs() < 1e-9, "after the last drop");
        assert_eq!(l.why, "lands where its bass goes out");
        let outro = shape(&[(16.0, Some(Drop)), (104.0, Some(Outro))]);
        let l = outro.landing().unwrap();
        assert!((l.bar - 104.0).abs() < 1e-9 && l.bassless);
        assert_eq!(l.why, "lands on its outro");
    }

    #[test]
    fn an_outro_followed_by_more_still_takes_the_drop() {
        let s = shape(&[(16.0, Some(Drop)), (96.0, Some(Outro)), (112.0, None)]);
        let l = s.landing().unwrap();
        assert!((l.bar - 96.0).abs() < 1e-9 && l.bassless, "{l:?}");
        assert!((l.room_from - 16.0).abs() < 1e-9);
    }

    #[test]
    fn a_last_section_of_unknown_bass_takes_the_drop() {
        let s = shape(&[(16.0, None), (64.0, None), (96.0, None)]);
        let l = s.landing().unwrap();
        assert!((l.bar - 96.0).abs() < 1e-9 && !l.bassless, "{l:?}");
        assert!((l.room_from - 64.0).abs() < 1e-9);
        assert_eq!(l.why, "lands on its last section change");
        assert_eq!(s.intro(), None, "no part with the bass: no intro");
    }

    #[test]
    fn a_track_ending_with_its_bass_lands_where_its_music_ends() {
        let mut levels = flat(128);
        levels[120..].fill(0.1);
        let s = Shape::new(
            &map(&[(16.0, Some(Drop)), (64.0, Some(Down)), (96.0, Some(Drop))]),
            &levels,
            128.0,
        );
        let l = s.landing().unwrap();
        assert!(!l.bassless);
        assert!((l.bar - 120.0).abs() < 1e-9, "the faded tail is outro");
        assert!((l.room_from - 96.0).abs() < 1e-9);
    }

    #[test]
    fn a_track_without_a_map_has_no_intro_nor_landing() {
        let s = Shape::new(&[], &flat(64), 64.0);
        assert_eq!(s.changes, []);
        assert_eq!(s.intro(), None);
        assert_eq!(s.landing(), None);
        assert!((s.music_end - 64.0).abs() < 1e-9 && s.first_sound.abs() < 1e-9);
        let one_part = shape(&[(0.0, Some(Groove))]);
        assert_eq!((one_part.intro(), one_part.landing()), (None, None));
    }
}
