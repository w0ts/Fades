//! Moving a hot cue to another pad by dragging it there: the cue keeps
//! everything (place, loop length, type, name, colour) and only changes
//! pad; a cue already on the pad it lands on takes the pad it left, so the
//! two swap. A plain click on a pad still plays it: only a press that
//! moves past egui's click distance becomes a drag.
//!
//! The rules are pure ([`onto`], [`PadDrag::onto`]); the deck's pads carry
//! the drag (`deck_view::pad_drag`) and the move goes through the cue
//! edits (`cue_list::CueEdit::MovePad`): one undo step, stored and sent to
//! the engine like any other.

use fades_engine::HOTCUES;

use crate::cue_list::CueList;

/// A hot cue pad being dragged: deck `deck`'s pad `slot`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PadDrag {
    pub deck: usize,
    pub slot: usize,
}

impl PadDrag {
    /// The pad the drag comes from, when dropping it on deck `deck`'s pad
    /// `slot` moves a cue: a pad of the same deck, not the one it left.
    pub fn onto(self, deck: usize, slot: usize) -> Option<usize> {
        (self.deck == deck && self.slot != slot && slot < HOTCUES).then_some(self.slot)
    }
}

/// Moves cue `id` from its pad onto pad `to`; a cue already on `to` takes
/// the pad it left. Whether anything changed: not for a cue on no pad,
/// one dropped on its own pad, or a pad that does not exist.
pub fn onto(list: &mut CueList, id: u32, to: usize) -> bool {
    let Some(from) = list.get(id).and_then(|c| c.hotcue).map(usize::from) else {
        return false;
    };
    if from == to || to >= HOTCUES {
        return false;
    }
    let there = list.on_slot(to).map(|(other, _)| other);
    if !list.set_slot(id, Some(to)) {
        return false;
    }
    if let Some(other) = there {
        list.set_slot(other, Some(from));
    }
    true
}

#[cfg(test)]
mod tests {
    use fades_library::CuePoint;
    use fades_library::automatic_cues::FilledSlot;

    use super::*;
    use crate::cue_list::CueEdit;
    use crate::section_cues;

    fn cue(kind: i32, name: &str, start_s: f64, hotcue: Option<u8>) -> CuePoint {
        CuePoint {
            kind,
            name: name.into(),
            start_s,
            len_s: 0.0,
            hotcue,
            display_order: 0,
            repeats: -1,
            color: None,
        }
    }

    fn id_on(list: &CueList, slot: usize) -> u32 {
        list.on_slot(slot).expect("a cue on the pad").0
    }

    #[test]
    fn a_cue_dropped_on_an_empty_pad_moves_there_with_all_it_has() {
        let looped = CuePoint {
            len_s: 2.0,
            color: Some("#FF8800".into()),
            ..cue(CuePoint::LOOP, "Riff", 4.0, Some(0))
        };
        let mut list = CueList::new(&[looped.clone(), cue(CuePoint::CUE, "", 1.0, Some(1))]);
        let id = id_on(&list, 0);
        assert!(list.apply(id, &CueEdit::MovePad(2), None));
        assert!(list.on_slot(0).is_none(), "the pad it left is empty");
        assert_eq!(
            list.get(id),
            Some(&CuePoint {
                hotcue: Some(2),
                ..looped
            }),
            "only its pad changed"
        );
        let pads = list.hotcues();
        assert_eq!(pads[2].and_then(|h| h.loop_s), Some(2.0), "still a loop");
        assert!(pads[1].is_some(), "the other pad stays");
    }

    #[test]
    fn a_cue_dropped_on_a_set_pad_swaps_with_its_cue() {
        let mut list = CueList::new(&[
            cue(CuePoint::CUE, "A", 1.0, Some(1)),
            cue(CuePoint::LOOP, "B", 5.0, Some(2)),
        ]);
        let (a, b) = (id_on(&list, 1), id_on(&list, 2));
        assert!(onto(&mut list, a, 2));
        assert_eq!(id_on(&list, 2), a);
        assert_eq!(id_on(&list, 1), b, "B took the pad A left");
        assert_eq!(list.cues().count(), 2, "no cue lost or added");
        assert!(onto(&mut list, a, 1), "and back");
        assert_eq!((id_on(&list, 1), id_on(&list, 2)), (a, b));
    }

    #[test]
    fn nothing_moves_onto_its_own_pad_a_missing_pad_or_from_no_pad() {
        let mut list = CueList::new(&[
            cue(CuePoint::CUE, "A", 1.0, Some(0)),
            cue(CuePoint::CUE, "memory", 3.0, None),
        ]);
        let a = id_on(&list, 0);
        let memory = list.entries().find(|(_, c)| c.hotcue.is_none()).unwrap().0;
        let before = list.clone();
        assert!(!onto(&mut list, a, 0), "its own pad");
        assert!(!onto(&mut list, a, HOTCUES), "no such pad");
        assert!(!onto(&mut list, memory, 3), "a memory cue has no pad");
        assert!(!onto(&mut list, 999, 3), "no such cue");
        assert_eq!(list, before);
    }

    #[test]
    fn a_drop_moves_only_between_pads_of_the_same_deck() {
        let drag = PadDrag { deck: 1, slot: 2 };
        assert_eq!(drag.onto(1, 5), Some(2));
        assert_eq!(drag.onto(1, 2), None, "back on its own pad");
        assert_eq!(drag.onto(0, 5), None, "another deck's pad");
        assert_eq!(drag.onto(1, HOTCUES), None, "no such pad");
    }

    /// Section cues filled on pads 1–3, as the filling remembers them.
    fn filled() -> (Vec<CuePoint>, Vec<FilledSlot>) {
        let auto = |name: &str, start_s, slot| {
            cue(
                CuePoint::SECTION,
                &section_cues::name(name),
                start_s,
                Some(slot),
            )
        };
        let cues = vec![
            auto("Intro", 0.0, 0),
            auto("Build", 32.0, 1),
            auto("Drop", 64.0, 2),
        ];
        let memory = section_cues::asked_for(&cues);
        (cues, memory)
    }

    fn moved(cues: &[CuePoint], from: usize, to: usize) -> Vec<CuePoint> {
        let mut list = CueList::new(cues);
        let id = id_on(&list, from);
        assert!(onto(&mut list, id, to));
        list.cues().cloned().collect()
    }

    #[test]
    fn a_moved_section_cue_is_the_user_s_and_the_pad_it_left_stays_empty() {
        let (cues, memory) = filled();
        let after = moved(&cues, 0, 5);
        let intro = after.iter().find(|c| c.hotcue == Some(5)).unwrap();
        assert!(section_cues::is_auto(intro), "it keeps its name");
        assert!(
            !section_cues::untouched(intro, &memory),
            "but it is the user's"
        );
        let taken: Vec<u8> = section_cues::taken_back(&after, &memory)
            .iter()
            .map(|t| t.slot)
            .collect();
        assert_eq!(taken, [0, 5], "the pad it left and the one it took");
        // The filling puts nothing back on pad 1 and leaves the moved cue.
        let starts = [crate::track_sections::Section {
            start_s: 0.0,
            name: "Intro".into(),
            kind: Some(fades_analysis::section_map::PartKind::Intro),
            cue: None,
        }];
        let (refilled, _) = section_cues::fill(&after, &starts, 120.0, &memory);
        let now = refilled.unwrap_or(after);
        assert!(now.iter().all(|c| c.hotcue != Some(0)), "{now:?}");
        assert!(now.iter().any(|c| c.hotcue == Some(5) && c.start_s == 0.0));
    }

    #[test]
    fn swapped_section_cues_are_both_the_user_s() {
        let (cues, memory) = filled();
        let after = moved(&cues, 0, 2);
        for slot in [0, 2] {
            let c = after.iter().find(|c| c.hotcue == Some(slot)).unwrap();
            assert!(!section_cues::untouched(c, &memory), "pad {slot}");
        }
        let build = after.iter().find(|c| c.hotcue == Some(1)).unwrap();
        assert!(section_cues::untouched(build, &memory), "pad 2 not moved");
    }

    #[test]
    fn a_track_never_filled_remembers_its_section_cues_before_a_move() {
        let (cues, _) = filled();
        let memory = section_cues::before_move(&cues, &[]).expect("remembered");
        assert_eq!(memory, section_cues::asked_for(&cues));
        let after = moved(&cues, 1, 6);
        let build = after.iter().find(|c| c.hotcue == Some(6)).unwrap();
        assert!(!section_cues::untouched(build, &memory));
        assert!(
            section_cues::taken_back(&after, &memory)
                .iter()
                .any(|t| t.slot == 1)
        );
        assert_eq!(section_cues::before_move(&cues, &memory), None, "kept");
        let own = [cue(CuePoint::CUE, "Mine", 1.0, Some(0))];
        assert_eq!(section_cues::before_move(&own, &[]), None, "no section cue");
    }
}
