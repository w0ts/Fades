use super::*;
use crate::cue_list::CueEdit;

fn found(at: &[(f64, &str)]) -> Vec<AutomaticCue> {
    at.iter()
        .map(|&(start_s, key)| AutomaticCue {
            start_s,
            kind: SECTION.into(),
            name: Some(key.into()),
            strength: 0.0,
        })
        .collect()
}

fn section(start_s: f64, name: &str) -> CuePoint {
    section_cue(start_s, name)
}

fn gone(start_s: f64) -> CuePoint {
    CuePoint {
        kind: CuePoint::NO_SECTION,
        ..section_cue(start_s, "")
    }
}

/// A bar at 120 BPM.
const NEAR: f64 = 2.0;

fn starts_of(found: &[AutomaticCue]) -> Vec<Section> {
    starts(None, found, NEAR)
}

fn cue(start_s: f64) -> CuePoint {
    CuePoint {
        kind: CuePoint::CUE,
        ..section_cue(start_s, "")
    }
}

/// 120 BPM from 0 s: a bar is 2 s.
fn grid() -> TempoMap {
    TempoMap::constant(120.0, 0.0).unwrap()
}

#[test]
fn a_found_map_is_kept_with_the_automatic_cues_and_read_back() {
    let placed = [
        Placed {
            start_s: 0.0,
            kind: PartKind::Intro,
        },
        Placed {
            start_s: 32.0,
            kind: PartKind::Drop,
        },
    ];
    let stored = to_store(&FoundMap {
        parts: placed.to_vec(),
        from_stems: false,
    });
    assert!(stored.iter().all(is_section));
    assert!(!map_from_stems(&stored), "from the mix");
    let finer = to_store(&FoundMap {
        parts: placed.to_vec(),
        from_stems: true,
    });
    assert!(map_from_stems(&finer));
    assert!(!map_from_stems(&[]), "no map at all");
    let earlier: Vec<AutomaticCue> = finer
        .iter()
        .map(|c| AutomaticCue {
            strength: 1.0,
            ..c.clone()
        })
        .collect();
    assert!(
        !map_from_stems(&earlier),
        "found from stems under the earlier rules: looked for again"
    );
    let shown = starts(None, &stored, NEAR);
    let names: Vec<(&str, Option<PartKind>, Option<u32>)> = shown
        .iter()
        .map(|s| (s.name.as_str(), s.kind, s.cue))
        .collect();
    assert_eq!(
        names,
        [
            ("Intro", Some(PartKind::Intro), None),
            ("Drop", Some(PartKind::Drop), None)
        ]
    );
    let mut auto = AutomaticCues::default();
    assert!(!has_map(&auto));
    auto.cues = stored;
    assert!(has_map(&auto));
}

#[test]
fn drop_and_break_markers_and_later_kinds_are_not_sections() {
    let mut cues = found(&[(0.0, "intro"), (8.0, "riser")]);
    cues.push(AutomaticCue {
        start_s: 16.0,
        kind: "drop".into(),
        name: None,
        strength: 1.0,
    });
    let shown = starts(None, &cues, NEAR);
    assert_eq!(
        shown.len(),
        1,
        "an unknown kind and a drop marker are left out"
    );
}

#[test]
fn the_users_sections_stand_beside_the_found_ones_and_a_found_one_near_yields() {
    let list = CueList::new(&[section(33.5, "Drop"), cue(5.0), section(48.0, "My Thing")]);
    let found = found(&[(0.0, "intro"), (32.0, "groove"), (64.0, "outro")]);
    let shown = starts(Some(&list), &found, NEAR);
    let got: Vec<(f64, &str, Option<PartKind>, bool)> = shown
        .iter()
        .map(|s| (s.start_s, s.name.as_str(), s.kind, s.cue.is_some()))
        .collect();
    assert_eq!(
        got,
        [
            (0.0, "Intro", Some(PartKind::Intro), false),
            (33.5, "Drop", Some(PartKind::Drop), true),
            (48.0, "My Thing", None, true),
            (64.0, "Outro", Some(PartKind::Outro), false)
        ],
        "the groove at 32 s yields to the user's drop at 33.5 s, within a bar"
    );
    let empty = CueList::new(&[section(4.0, "  ")]);
    assert_eq!(starts(Some(&empty), &[], NEAR)[0].name, "Section");
}

#[test]
fn a_removed_mark_keeps_the_found_section_near_it_hidden() {
    let list = CueList::new(&[gone(30.5)]);
    let map = found(&[(0.0, "intro"), (32.0, "groove"), (64.0, "outro")]);
    let names: Vec<String> = starts(Some(&list), &map, NEAR)
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert_eq!(names, ["Intro", "Outro"]);
    // Found again elsewhere (more than half a bar away): it shows.
    let moved = found(&[(0.0, "intro"), (40.0, "groove")]);
    assert_eq!(starts(Some(&list), &moved, NEAR).len(), 2);
}

#[test]
fn a_pad_filled_from_the_map_is_not_a_section_of_the_users() {
    let pad = CuePoint {
        hotcue: Some(0),
        ..section(32.5, "auto: Drop")
    };
    let map = found(&[(0.0, "intro"), (32.0, "groove")]);
    let list = CueList::new(std::slice::from_ref(&pad));
    let names: Vec<String> = starts(Some(&list), &map, NEAR)
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert_eq!(names, ["Intro", "Groove"], "the map stays the analysis's");
    assert_eq!(
        left_behind(&pad, &CueEdit::Delete, &map, (&[], NEAR)),
        None,
        "deleting the pad hides nothing"
    );
    let renamed = CuePoint {
        name: "Big drop".into(),
        ..pad
    };
    let list = CueList::new(&[renamed]);
    let names: Vec<String> = starts(Some(&list), &map, NEAR)
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert_eq!(names, ["Intro", "Big drop"], "renamed, it is the user's");
}

#[test]
fn a_found_section_opened_becomes_a_cue_with_its_start_and_name() {
    let shown = starts_of(&found(&[(16.0, "drop")]));
    let made = as_cue(&shown[0]);
    assert_eq!(
        (made.kind, made.start_s, made.name.as_str(), made.hotcue),
        (CuePoint::SECTION, 16.0, "Drop", None)
    );
}

#[test]
fn deleting_or_moving_a_section_off_a_found_one_leaves_a_mark() {
    let found = found(&[(0.0, "intro"), (32.0, "groove")]);
    let on_found = section(33.2, "Groove");
    let mark = |edit: &CueEdit, cues: &[CuePoint]| {
        left_behind(&on_found, edit, &found, (cues, NEAR)).map(|c| (c.kind, c.start_s))
    };
    let at_found = Some((CuePoint::NO_SECTION, 32.0));
    assert_eq!(mark(&CueEdit::Delete, &[]), at_found);
    assert_eq!(mark(&CueEdit::MoveTo(36.0), &[]), at_found);
    assert_eq!(mark(&CueEdit::Type(CueKind::Cue), &[]), at_found);
    assert_eq!(mark(&CueEdit::MoveTo(34.5), &[]), None, "still there");
    assert_eq!(mark(&CueEdit::Rename("Drop".into()), &[]), None);
    assert_eq!(mark(&CueEdit::Pad(Some(1)), &[]), None);
    assert_eq!(
        mark(&CueEdit::Delete, &[gone(32.0)]),
        None,
        "marked already"
    );
    // A section of the user's own, with no found one there: nothing.
    let own = section(48.0, "Mine");
    assert_eq!(
        left_behind(&own, &CueEdit::Delete, &found, (&[], NEAR)),
        None
    );
    // A plain cue is no section.
    assert_eq!(
        left_behind(&cue(32.0), &CueEdit::Delete, &found, (&[], NEAR)),
        None
    );
}

#[test]
fn a_section_named_by_the_user_stands_for_the_found_one_it_hides() {
    let list = CueList::new(&[
        section(33.0, "Big one"),
        section(48.0, "Mine"),
        section(64.5, "Outro"),
    ]);
    let map = found(&[(0.0, "intro"), (32.0, "drop"), (64.0, "down")]);
    let shown = starts(Some(&list), &map, NEAR);
    let kinds: Vec<(f64, Option<PartKind>)> = shown
        .iter()
        .map(|s| (s.start_s, standing_for(s, &map, NEAR)))
        .collect();
    assert_eq!(
        kinds,
        [
            (0.0, Some(PartKind::Intro)),
            (33.0, Some(PartKind::Drop)),
            (48.0, None),
            (64.5, Some(PartKind::Outro))
        ],
        "a free name takes the hidden drop's kind; none hidden: unknown; a kind's word wins"
    );
}

#[test]
fn the_reach_is_one_bar() {
    assert!((near_s(0.5) - 2.0).abs() < 1e-12);
}

#[test]
fn bars_count_from_their_sections_start() {
    let g = grid();
    let shown = starts_of(&found(&[(0.0, "intro"), (16.0, "drop")]));
    assert_eq!(index_at(&shown, -1.0), Some(0));
    assert_eq!(index_at(&shown, 15.9), Some(0));
    assert_eq!(index_at(&shown, 16.0), Some(1));
    assert_eq!(index_at(&[], 3.0), None);
    assert_eq!(bar_number(&g, 0.0, 0.0), 1);
    assert_eq!(bar_number(&g, 0.0, 14.0), 8);
    assert_eq!(
        bar_number(&g, 16.0, 16.0),
        1,
        "restarts at the next section"
    );
    assert_eq!(bar_number(&g, 16.0, 20.0), 3);
}

#[test]
fn spans_cover_the_track_from_its_start() {
    let shown = starts_of(&found(&[(1.0, "intro"), (16.0, "drop")]));
    assert_eq!(spans(&shown, 40.0), [(0.0, 16.0), (16.0, 40.0)]);
    assert_eq!(spans(&[], 40.0), []);
}

#[test]
fn every_kind_has_a_word_its_cue_name_reads_back() {
    for kind in PartKind::ALL {
        assert_eq!(PartKind::from_key(word(kind)), Some(kind));
    }
}

#[test]
fn a_new_map_takes_the_old_ones_place_and_keeps_the_drops_and_breaks() {
    let drop = AutomaticCue {
        start_s: 8.0,
        kind: fades_library::automatic_cues::DROP.into(),
        name: None,
        strength: 0.7,
    };
    let stored = AutomaticCues {
        grid: Some((120.0, 0.0)),
        map: None,
        cues: [vec![drop.clone()], found(&[(0.0, "intro"), (16.0, "drop")])].concat(),
    };
    let placed = [Placed {
        start_s: 4.0,
        kind: PartKind::Build,
    }];
    let kept = with_map(
        stored,
        &FoundMap {
            parts: placed.to_vec(),
            from_stems: false,
        },
    );
    assert_eq!(kept.grid, Some((120.0, 0.0)));
    assert_eq!(kept.cues, [vec![drop], found(&[(4.0, "build")])].concat());
}

#[test]
fn the_transition_plans_across_a_found_section_of_the_kind_before() {
    let seen = |found: &[AutomaticCue], own: &[CuePoint]| -> Vec<f64> {
        let list = CueList::new(own);
        let starts = starts(Some(&list), found, 0.5);
        changes(&starts, found, 0.5).iter().map(|c| c.0).collect()
    };
    let map = found(&[
        (0.0, "intro"),
        (30.0, "groove"),
        (60.0, "groove"),
        (90.0, "break"),
        (120.0, "groove"),
    ]);
    // As when the two grooves were one section.
    assert_eq!(seen(&map, &[]), [0.0, 30.0, 90.0, 120.0]);
    let own = section(45.0, "Drop");
    assert_eq!(seen(&map, &[own]), [0.0, 30.0, 45.0, 90.0, 120.0]);
    assert_eq!(seen(&map, &[gone(90.0)]), [0.0, 30.0, 120.0]);
    let there = section(60.0, "Groove");
    assert_eq!(
        seen(&map, &[there]),
        [0.0, 30.0, 60.0, 90.0, 120.0],
        "the user's own counts"
    );
}
