//! The deck's grid edits, on the track's tempo map. A map of one tempo
//! changes as the single-tempo grid always did; otherwise an edit acts on
//! the stretch at the playhead.

use fades_engine::wrap_phase;
use fades_formats::tempo::{Beats, Helper, TempoMap};

const MAX_DOUBLED_BPM: f64 = 300.0;
const MIN_HALVED_BPM: f64 = 40.0;
const NUDGE_BPM: f64 = 0.01;
const MOVE_S: f64 = 0.010;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GridEdit {
    SetBpm(f64),
    Double,
    Half,
    Nudge(i32),
    MoveMarker(i32),
    /// The marker moved by these seconds (a controller's turn).
    MoveMarkerBy(f64),
    SetMarker,
    /// A tempo marker at the playhead: the tempo may change from it on.
    AddMarker,
    /// The marker of the stretch at the playhead taken away.
    RemoveMarker,
    CopyPhase(f64),
    /// Moves the grid by a phase (in beats) that holds against the master:
    /// the beats sound together, so the gap is the grid's error.
    FixPhase(f64),
    /// Pin `index` moved to `to_s` (the Track Editor's drag).
    MoveAnchor {
        index: usize,
        to_s: f64,
    },
    /// One tempo everywhere: the main tempo (of a track `end_s` long),
    /// from the first bar.
    MakeConstant {
        end_s: f64,
    },
    /// A helper placed (the Track Editor).
    AddHelper(Helper),
    /// Helper `index` taken away.
    RemoveHelper(usize),
    /// Helper `index` moved to `to_s`.
    MoveHelper {
        index: usize,
        to_s: f64,
    },
}

/// The map after `edit` at the playhead `position_s` (in the Track Editor,
/// the place pointed at); `None` when it does not apply. The helpers stay
/// where they are, unless the edit is of them.
pub fn apply(map: &TempoMap, edit: GridEdit, position_s: f64) -> Option<TempoMap> {
    let mut helpers = map.helpers().to_vec();
    match edit {
        GridEdit::AddHelper(helper) => helpers.push(helper),
        GridEdit::RemoveHelper(index) => {
            if index >= helpers.len() {
                return None;
            }
            helpers.remove(index);
        }
        GridEdit::MoveHelper { index, to_s } => helpers.get_mut(index)?.time_s = to_s,
        _ => {
            return grid_apply(map, edit, position_s).map(|m| m.with_helpers(helpers));
        }
    }
    Some(map.clone().with_helpers(helpers))
}

/// The edits of the grid itself.
fn grid_apply(map: &TempoMap, edit: GridEdit, position_s: f64) -> Option<TempoMap> {
    let marker = map.anchor_index_at(position_s);
    let moved_by = |s: f64| map.with_anchor_moved(marker, map.anchors()[marker].time_s + s);
    match edit {
        GridEdit::SetBpm(b) => map.with_bpm_at(position_s, b),
        GridEdit::Double => map
            .with_beats_scaled(2.0)
            .filter(|m| m.local_bpm(position_s) <= MAX_DOUBLED_BPM),
        GridEdit::Half => map
            .with_beats_scaled(0.5)
            .filter(|m| m.local_bpm(position_s) >= MIN_HALVED_BPM),
        GridEdit::Nudge(steps) => map.with_bpm_at(
            position_s,
            map.local_bpm(position_s) + f64::from(steps) * NUDGE_BPM,
        ),
        GridEdit::MoveMarker(steps) => moved_by(f64::from(steps) * MOVE_S),
        GridEdit::MoveMarkerBy(seconds) => moved_by(seconds),
        GridEdit::SetMarker => map.with_anchor_moved(marker, position_s),
        GridEdit::AddMarker => map.with_marker_at(position_s),
        GridEdit::RemoveMarker => map.without_anchor(marker),
        GridEdit::CopyPhase(master_beat) => copy_phase(map, master_beat, position_s),
        GridEdit::FixPhase(phase) => {
            crate::grid_fix::fixed_map(map, position_s, phase, map.local_bpm(position_s))
        }
        GridEdit::MoveAnchor { index, to_s } => map.with_anchor_moved(index, to_s),
        GridEdit::MakeConstant { end_s } => {
            TempoMap::constant(map.main_bpm(end_s), map.first_bar_s())
        }
        GridEdit::AddHelper(_) | GridEdit::RemoveHelper(_) | GridEdit::MoveHelper { .. } => None,
    }
}

fn copy_phase(map: &TempoMap, master_beat: f64, position_s: f64) -> Option<TempoMap> {
    if map.local_bpm(position_s) < MIN_HALVED_BPM {
        return None;
    }
    if map.is_constant() {
        let anchor_s = map.anchors()[0].time_s;
        let beat = 60.0 / map.bpm();
        let offset = (position_s - master_beat * beat) % beat;
        return map.with_anchor_moved(0, (anchor_s / beat).floor() * beat + offset);
    }
    let gap = wrap_phase(map.beat_at(position_s) - master_beat);
    map.with_stretch_shifted(position_s, gap * map.period_at(position_s))
}

#[cfg(test)]
mod tests {
    use fades_formats::tempo::{Anchor, HelperKind};

    use super::*;

    fn grid() -> TempoMap {
        TempoMap::constant(128.0, 0.5).unwrap()
    }

    fn bpm(edit: GridEdit) -> Option<f64> {
        apply(&grid(), edit, 3.0).map(|g| g.bpm())
    }

    fn anchor(map: &TempoMap) -> f64 {
        map.anchors()[0].time_s
    }

    /// 120 BPM for 16 beats, then 128 for 16, which goes on.
    fn steps() -> TempoMap {
        let pin = |time_s, beat| Anchor { time_s, beat };
        TempoMap::new(vec![pin(0.0, 0), pin(8.0, 16), pin(15.5, 32)], 120.0).unwrap()
    }

    #[test]
    fn tempo_edits_keep_the_marker() {
        assert_eq!(bpm(GridEdit::Double), Some(256.0));
        assert_eq!(bpm(GridEdit::Half), Some(64.0));
        assert_eq!(bpm(GridEdit::Nudge(-3)), Some(128.0 + -3.0 * 0.01));
        assert_eq!(bpm(GridEdit::SetBpm(124.5)), Some(124.5));
        assert_eq!(bpm(GridEdit::SetBpm(0.0)), None);
        assert_eq!(
            apply(&grid(), GridEdit::Double, 3.0).map(|g| anchor(&g)),
            Some(0.5)
        );
    }

    #[test]
    fn double_and_half_stay_in_range() {
        let at = |bpm| TempoMap::constant(bpm, 0.5).unwrap();
        assert_eq!(apply(&at(151.0), GridEdit::Double, 0.0), None);
        assert_eq!(apply(&at(79.0), GridEdit::Half, 0.0), None);
        assert_eq!(
            apply(&at(150.0), GridEdit::Double, 0.0).map(|g| g.bpm()),
            Some(300.0)
        );
    }

    #[test]
    fn copy_phase_puts_the_playhead_at_the_masters_phase() {
        let grid = TempoMap::constant(120.0, 10.3).unwrap();
        let copied = apply(&grid, GridEdit::CopyPhase(57.25), 21.0).unwrap();
        assert!((anchor(&copied) - 9.875).abs() < 1e-9);
        let beat_at_playhead = copied.beat_at(21.0);
        assert!((beat_at_playhead - beat_at_playhead.floor() - 0.25).abs() < 1e-9);
        let slow = TempoMap::constant(39.0, 10.3).unwrap();
        assert_eq!(apply(&slow, GridEdit::CopyPhase(0.5), 21.0), None);
    }

    #[test]
    fn fixing_the_phase_moves_the_marker_by_that_part_of_a_beat() {
        let fixed = apply(&grid(), GridEdit::FixPhase(0.25), 3.0).unwrap();
        assert!((anchor(&fixed) - (0.5 + 0.25 * 60.0 / 128.0)).abs() < 1e-9);
        assert!((fixed.bpm() - 128.0).abs() < f64::EPSILON);
        // Before the file's start: a whole beat later, the same grid.
        let near_start = TempoMap::constant(128.0, 0.1).unwrap();
        let early = apply(&near_start, GridEdit::FixPhase(-0.5), 3.0).unwrap();
        assert!((anchor(&early) - (0.1 + 0.5 * 60.0 / 128.0)).abs() < 1e-9);
    }

    #[test]
    fn the_marker_moves_by_10_ms_or_to_the_playhead() {
        let moved = apply(&grid(), GridEdit::MoveMarker(-2), 3.0).unwrap();
        assert_eq!(anchor(&moved), 0.5 + -2.0 * 0.010);
        let turned = apply(&grid(), GridEdit::MoveMarkerBy(0.3), 3.0).unwrap();
        assert_eq!(anchor(&turned), 0.5 + 0.3);
        assert_eq!(
            apply(&grid(), GridEdit::SetMarker, 3.0).map(|g| anchor(&g)),
            Some(3.0)
        );
    }

    #[test]
    fn tempo_edits_change_the_stretch_at_the_playhead() {
        let m = apply(&steps(), GridEdit::Nudge(10), 10.0).unwrap();
        assert!((m.local_bpm(10.0) - 128.1).abs() < 1e-9);
        assert!(
            (m.local_bpm(4.0) - 120.0).abs() < 1e-9,
            "the stretch before stays"
        );
        let set = apply(&steps(), GridEdit::SetBpm(119.0), 4.0).unwrap();
        assert!((set.local_bpm(4.0) - 119.0).abs() < 1e-9);
        let double = apply(&steps(), GridEdit::Double, 10.0).unwrap();
        assert!((double.local_bpm(10.0) - 256.0).abs() < 1e-9);
        assert_eq!(
            apply(&double, GridEdit::Double, 10.0),
            None,
            "512 is too fast"
        );
    }

    #[test]
    fn markers_of_a_changing_tempo_move_add_and_go_at_the_playhead() {
        let moved = apply(&steps(), GridEdit::MoveMarker(1), 9.0).unwrap();
        assert_eq!(
            moved.anchors()[1].time_s,
            8.0 + 0.010,
            "the marker of that stretch"
        );
        let set = apply(&steps(), GridEdit::SetMarker, 9.0).unwrap();
        assert_eq!(set.anchors()[1].time_s, 9.0);
        let added = apply(&steps(), GridEdit::AddMarker, 20.1).unwrap();
        assert_eq!(added.anchors().len(), 4);
        let gone = apply(&added, GridEdit::RemoveMarker, 21.0).unwrap();
        assert_eq!(gone, steps());
        // As many as the track needs: the deck plays the whole map.
        let mut full = steps();
        for k in 0..20 {
            full = apply(&full, GridEdit::AddMarker, 20.0 + f64::from(k) * 5.0).unwrap();
        }
        assert_eq!(full.anchors().len(), 23);
    }

    fn helper(time_s: f64, kind: HelperKind) -> Helper {
        Helper { time_s, kind }
    }

    #[test]
    fn helpers_are_placed_moved_and_taken_away_and_grid_edits_keep_them() {
        let added = apply(
            &steps(),
            GridEdit::AddHelper(helper(9.0, HelperKind::Bar(5))),
            0.0,
        )
        .and_then(|m| apply(&m, GridEdit::AddHelper(helper(2.0, HelperKind::Beat)), 0.0))
        .unwrap();
        assert_eq!(added.anchors(), steps().anchors(), "the grid stays");
        assert_eq!(added.helpers()[0].time_s, 2.0, "in time order");
        let moved = apply(
            &added,
            GridEdit::MoveHelper {
                index: 1,
                to_s: 9.5,
            },
            0.0,
        )
        .unwrap();
        assert_eq!(moved.helpers()[1].time_s, 9.5);
        let edited = apply(&moved, GridEdit::SetBpm(126.0), 10.0).unwrap();
        assert_eq!(edited.helpers(), moved.helpers());
        let fixed = apply(&moved, GridEdit::FixPhase(0.25), 10.0).unwrap();
        assert_eq!(fixed.helpers(), moved.helpers());
        let removed = apply(&moved, GridEdit::RemoveHelper(0), 0.0).unwrap();
        assert_eq!(removed.helpers().len(), 1);
        assert_eq!(apply(&removed, GridEdit::RemoveHelper(3), 0.0), None);
        assert_eq!(
            apply(
                &removed,
                GridEdit::MoveHelper {
                    index: 3,
                    to_s: 1.0
                },
                0.0
            ),
            None
        );
    }

    #[test]
    fn an_anchor_moves_and_a_changing_tempo_is_made_constant() {
        let moved = apply(
            &steps(),
            GridEdit::MoveAnchor {
                index: 1,
                to_s: 8.2,
            },
            0.0,
        )
        .unwrap();
        assert_eq!(moved.anchors()[1].time_s, 8.2);
        assert_eq!(
            apply(
                &steps(),
                GridEdit::MoveAnchor {
                    index: 1,
                    to_s: 16.0
                },
                0.0
            ),
            None
        );
        let constant = apply(&steps(), GridEdit::MakeConstant { end_s: 60.0 }, 0.0).unwrap();
        assert!(constant.is_constant());
        assert!(
            (constant.bpm() - 128.0).abs() < 1e-9,
            "the tempo playing longest"
        );
        assert_eq!(constant.anchors()[0].time_s, 0.0, "from the first bar");
    }

    #[test]
    fn the_phase_of_a_changing_tempo_moves_the_stretch_at_the_playhead() {
        let fixed = apply(&steps(), GridEdit::FixPhase(0.25), 10.0).unwrap();
        let shift = 0.25 * 60.0 / 128.0;
        assert!((fixed.anchors()[1].time_s - (8.0 + shift)).abs() < 1e-9);
        assert!((fixed.anchors()[2].time_s - (15.5 + shift)).abs() < 1e-9);
        assert_eq!(fixed.anchors()[0].time_s, 0.0);
        let copied = apply(&steps(), GridEdit::CopyPhase(7.25), 10.0).unwrap();
        let beat = copied.beat_at(10.0);
        assert!((beat - beat.floor() - 0.25).abs() < 1e-9, "{beat}");
    }
}
