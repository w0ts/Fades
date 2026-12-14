//! Automatic cues on the app's side: every analysis marks the drops and
//! breaks of a track and keeps them in the library
//! (`fades_library::automatic_cues`), apart from the user's hotcues and
//! with no limit on how many. The decks show them as quiet markers; the user
//! jumps to one or makes it a hotcue. "Set Section Cues" and the library
//! tools pick their hotcues from them instead of looking again.
//!
//! The rules here are pure; the drawing is in `deck_view/automatic_cues.rs`,
//! the wiring in `app/automatic_cues.rs` and `browser/automatic_cues.rs`.

use std::cell::RefCell;

use fades_analysis::sections::{self, Candidate, Section, SectionKind};
use fades_analysis::tempo::Beatgrid;
use fades_decode::Track;
use fades_engine::{CueKind, HOTCUES, HotcuePoint};
use fades_formats::tempo::{Beats, TempoMap};
use fades_library::automatic_cues::{self as stored, AutomaticCue, AutomaticCues};

use crate::automation::span::MixMark;
use crate::i18n::tr;
use crate::track_store::HotcueSet;

/// Two grids closer than this (BPM and seconds) are the same grid.
const SAME_GRID: f64 = 1e-6;

/// The automatic cues of a decoded track on the grid an analysis found:
/// its tempo map when the tempo changes, else its steady grid. `None`
/// without either.
pub fn find(
    track: &Track,
    grid: Option<Beatgrid>,
    map: Option<&TempoMap>,
) -> Option<AutomaticCues> {
    let map = map
        .cloned()
        .or_else(|| grid.and_then(|g| TempoMap::constant(g.bpm, g.anchor_s)))?;
    Some(from_found(&map, &sections::find_all(track, &map)))
}

/// What the section finder found on `map`, as the library keeps it: the
/// tempo and first marker, and the whole map when its tempo changes.
pub fn from_found(map: &TempoMap, found: &[Candidate]) -> AutomaticCues {
    AutomaticCues {
        grid: Some((map.bpm(), map.anchors()[0].time_s)),
        map: (!map.is_constant()).then(|| map.clone()),
        cues: found
            .iter()
            .map(|c| AutomaticCue {
                start_s: c.time_s,
                kind: kind_text(c.kind).into(),
                name: None,
                strength: c.score,
            })
            .collect(),
    }
}

fn kind_text(kind: SectionKind) -> &'static str {
    match kind {
        SectionKind::Drop => stored::DROP,
        SectionKind::Break => stored::BREAK,
    }
}

/// The stored cues the section finder knows, as it found them; kinds of a
/// later version are left out.
pub fn candidates(found: &AutomaticCues) -> Vec<Candidate> {
    found
        .cues
        .iter()
        .filter_map(|c| {
            let kind = match c.kind.as_str() {
                stored::DROP => SectionKind::Drop,
                stored::BREAK => SectionKind::Break,
                _ => return None,
            };
            Some(Candidate {
                time_s: c.start_s,
                kind,
                score: c.strength,
            })
        })
        .collect()
}

/// Whether `found` was found on the track's grid as it is now.
pub fn fresh(found: &AutomaticCues, map: &TempoMap) -> bool {
    if !map.is_constant() {
        return found.map.as_ref() == Some(map);
    }
    let anchor = map.anchors()[0].time_s;
    found.map.is_none()
        && found.grid.is_some_and(|(bpm, anchor_s)| {
            (bpm - map.bpm()).abs() < SAME_GRID && (anchor_s - anchor).abs() < SAME_GRID
        })
}

/// The ones that fit in the hotcue slots, chosen as the section finder
/// chooses (a break with the drop after it first, then the clearest); bars
/// at the main tempo.
pub fn for_hotcues(all: &[Candidate], map: &TempoMap) -> Vec<Section> {
    let last = map.anchors().last().map_or(0.0, |a| a.time_s);
    let bar_s = 60.0 / map.main_bpm(last) * 4.0;
    sections::pick(all.to_vec(), HOTCUES, bar_s)
        .into_iter()
        .map(Section::from)
        .collect()
}

/// How a cue reads: its name, else its kind.
pub fn label(cue: &AutomaticCue) -> String {
    if let Some(name) = cue.name.as_deref().filter(|n| !n.trim().is_empty()) {
        return name.to_owned();
    }
    match cue.kind.as_str() {
        stored::DROP => tr("Drop").to_owned(),
        stored::BREAK => tr("Break").to_owned(),
        other => {
            let mut chars = other.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(chars).collect()
            })
        }
    }
}

/// The first free hotcue slot.
pub fn free_slot(hotcues: &HotcueSet) -> Option<usize> {
    hotcues.iter().position(Option::is_none)
}

/// The type a hotcue made from an automatic cue takes: a drop or a break
/// as found, a plain cue for kinds of a later version.
pub fn cue_kind(cue: &AutomaticCue) -> CueKind {
    match cue.kind.as_str() {
        stored::DROP => CueKind::Drop,
        stored::BREAK => CueKind::Break,
        _ => CueKind::Cue,
    }
}

/// The hotcue an automatic cue becomes, of its type.
pub fn hotcue_point(cue: &AutomaticCue) -> HotcuePoint {
    HotcuePoint {
        start_s: cue.start_s,
        kind: cue_kind(cue),
        loop_s: None,
    }
}

/// What the user asked of a marker on a deck, for the app to carry out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    /// Copy cue `n` of the deck's list into the first free hotcue slot.
    MakeHotcue(usize),
    /// Make the found section map the track's own section cues and open
    /// the menu of section `n` of the map shown (`track_sections::starts`).
    EditSection(usize),
}

/// The automatic cues a deck shows.
#[derive(Debug, Default)]
pub struct Marks {
    /// The track `cues` were read for; `None` until they are read.
    pub read_for: Option<i64>,
    pub cues: Vec<AutomaticCue>,
    /// Where the automatic transition in flight shows on this deck.
    pub mix: Option<MixMark>,
    /// Asked while drawing (which only borrows the deck), done by the app.
    requests: RefCell<Vec<Request>>,
}

impl Marks {
    /// Passes a request on to the app.
    pub fn ask(&self, request: Request) {
        self.requests.borrow_mut().push(request);
    }

    /// The requests since the last call.
    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(self.requests.get_mut())
    }

    /// Whether the cues must be read (again) for the deck's track.
    pub fn stale(&self, track: Option<i64>) -> bool {
        self.read_for != track
    }

    /// The cues of `track` from now on.
    pub fn set(&mut self, track: Option<i64>, cues: Vec<AutomaticCue>) {
        self.read_for = track;
        self.cues = cues;
        self.requests.get_mut().clear();
    }

    /// Reads the cues again at the next frame.
    pub fn forget(&mut self) {
        self.read_for = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(at: &[(f64, SectionKind, f32)]) -> Vec<Candidate> {
        at.iter()
            .map(|&(time_s, kind, score)| Candidate {
                time_s,
                kind,
                score,
            })
            .collect()
    }

    fn grid() -> TempoMap {
        TempoMap::constant(120.0, 0.25).unwrap()
    }

    #[test]
    fn found_cues_go_to_the_library_and_come_back_the_same() {
        let all = found(&[
            (32.0, SectionKind::Break, 0.4),
            (64.0, SectionKind::Drop, 0.9),
        ]);
        let kept = from_found(&grid(), &all);
        assert_eq!(kept.grid, Some((120.0, 0.25)));
        assert_eq!(kept.map, None);
        assert_eq!(kept.cues[0].kind, "break");
        assert_eq!(candidates(&kept), all);
        let mut later = kept.clone();
        later.cues.push(AutomaticCue {
            start_s: 80.0,
            kind: "riser".into(),
            name: None,
            strength: 0.1,
        });
        assert_eq!(candidates(&later), all, "unknown kinds are left out");
    }

    #[test]
    fn cues_found_on_another_grid_are_not_fresh() {
        let kept = from_found(&grid(), &[]);
        assert!(fresh(&kept, &grid()));
        let moved = TempoMap::constant(120.0, 0.3).unwrap();
        assert!(!fresh(&kept, &moved));
        assert!(!fresh(&AutomaticCues::default(), &grid()));
        // A tempo that changes: fresh on that same map only.
        let steps = TempoMap::from_legacy(120.0, 0.25, &[60.4]).unwrap();
        let on_steps = from_found(&steps, &[]);
        assert_eq!(on_steps.map.as_ref(), Some(&steps));
        assert!(fresh(&on_steps, &steps));
        assert!(
            !fresh(&on_steps, &grid()),
            "the same tempo and anchor without the step"
        );
        assert!(!fresh(&kept, &steps));
        let nudged = TempoMap::from_legacy(120.0, 0.25, &[60.5]).unwrap();
        assert!(!fresh(&on_steps, &nudged));
    }

    #[test]
    fn hotcues_take_at_most_the_slots_and_keep_a_break_with_its_drop() {
        let mut at: Vec<(f64, SectionKind, f32)> = (0..12)
            .map(|i| (f64::from(i) * 40.0, SectionKind::Drop, 0.2))
            .collect();
        // A clear break and the drop 32 bars (64 s) later.
        at.push((500.0, SectionKind::Break, 0.9));
        at.push((564.0, SectionKind::Drop, 0.9));
        let picked = for_hotcues(&found(&at), &grid());
        assert_eq!(picked.len(), HOTCUES);
        assert!(picked.iter().any(|s| (s.time_s - 500.0).abs() < 1e-9));
        assert!(picked.iter().any(|s| (s.time_s - 564.0).abs() < 1e-9));
        assert!(picked.windows(2).all(|w| w[0].time_s < w[1].time_s));
    }

    #[test]
    fn a_cue_reads_by_its_name_else_its_kind() {
        let mut cue = AutomaticCue {
            start_s: 1.0,
            kind: "drop".into(),
            name: None,
            strength: 0.0,
        };
        assert_eq!(label(&cue), "Drop");
        cue.kind = "riser".into();
        assert_eq!(label(&cue), "Riser");
        cue.name = Some("Vocal in".into());
        assert_eq!(label(&cue), "Vocal in");
    }

    #[test]
    fn a_hotcue_goes_to_the_first_free_slot() {
        let point = hotcue_point(&AutomaticCue {
            start_s: 12.5,
            kind: "break".into(),
            name: None,
            strength: 0.0,
        });
        assert_eq!((point.start_s, point.kind), (12.5, CueKind::Break));
        let drop = AutomaticCue {
            start_s: 1.0,
            kind: "drop".into(),
            name: None,
            strength: 0.0,
        };
        assert_eq!(hotcue_point(&drop).kind, CueKind::Drop);
        let later = AutomaticCue {
            kind: "riser".into(),
            ..drop
        };
        assert_eq!(hotcue_point(&later).kind, CueKind::Cue, "a later kind");
        let mut set: HotcueSet = [None; HOTCUES];
        assert_eq!(free_slot(&set), Some(0));
        set[0] = Some(point);
        set[1] = Some(point);
        assert_eq!(free_slot(&set), Some(2));
        let full: HotcueSet = [Some(point); HOTCUES];
        assert_eq!(free_slot(&full), None);
    }

    #[test]
    fn on_a_changing_tempo_the_cues_land_on_the_map_s_bars() {
        // 32 bars at 120 BPM, then 32 at 128; the bass stops for bars 17
        // to 24 and 41 to 48.
        let map = TempoMap::new(
            vec![
                fades_formats::tempo::Anchor {
                    time_s: 0.0,
                    beat: 0,
                },
                fades_formats::tempo::Anchor {
                    time_s: 64.0,
                    beat: 128,
                },
                fades_formats::tempo::Anchor {
                    time_s: 124.0,
                    beat: 256,
                },
            ],
            120.0,
        )
        .unwrap();
        let rate = fades_analysis::signal::ANALYSIS_RATE;
        let samples: Vec<f32> = (0..(124.0 * f64::from(rate)) as usize)
            .flat_map(|i| {
                let t = i as f64 / f64::from(rate);
                let bar = (map.beat_at(t) / 4.0).floor() as i64;
                let quiet = (16..24).contains(&bar) || (40..48).contains(&bar);
                let level = if quiet { 0.1 } else { 1.0 };
                let s = (level * (std::f64::consts::TAU * 55.0 * t).sin() * 0.5) as f32;
                [s, s]
            })
            .collect();
        let track = Track::from_stereo(rate, samples);
        let steady = Beatgrid {
            bpm: 120.0,
            anchor_s: 0.0,
        };
        let found = find(&track, Some(steady), Some(&map)).expect("cues");
        assert_eq!(found.map.as_ref(), Some(&map));
        let starts: Vec<f64> = found.cues.iter().map(|c| c.start_s).collect();
        assert!(starts.iter().any(|&t| t > 64.0), "{starts:?}");
        for t in starts {
            let beat = map.beat_at(t);
            assert!(
                (beat / 4.0 - (beat / 4.0).round()).abs() < 1e-6,
                "{t} s is beat {beat}"
            );
        }
        let without = find(&track, Some(steady), None).expect("cues");
        assert_eq!(without.map, None, "the steady grid as before");
    }

    #[test]
    fn marks_are_read_again_when_the_track_changes_or_are_forgotten() {
        let mut marks = Marks::default();
        assert!(!marks.stale(None));
        assert!(marks.stale(Some(4)));
        marks.set(Some(4), Vec::new());
        assert!(!marks.stale(Some(4)));
        assert!(marks.stale(Some(5)));
        marks.forget();
        assert!(marks.stale(Some(4)));
        marks.ask(Request::MakeHotcue(2));
        assert_eq!(marks.take_requests(), [Request::MakeHotcue(2)]);
        assert_eq!(marks.take_requests(), []);
        marks.ask(Request::MakeHotcue(1));
        marks.set(Some(5), Vec::new());
        assert!(marks.take_requests().is_empty(), "a new track drops them");
    }
}
