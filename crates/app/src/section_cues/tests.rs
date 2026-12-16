use fades_analysis::section_map::PartKind;
use fades_engine::HOTCUES;
use fades_library::CuePoint;

use super::*;

fn cue(name: &str, start_s: f64, hotcue: Option<u8>) -> CuePoint {
    CuePoint {
        kind: CuePoint::CUE,
        name: name.into(),
        start_s,
        len_s: 0.0,
        hotcue,
        display_order: 0,
        repeats: -1,
        color: None,
    }
}

/// A section cue of an earlier version: "auto: Drop" typed as a drop.
fn old_pad(word: &str, start_s: f64, slot: u8) -> CuePoint {
    CuePoint {
        kind: if word == "Drop" {
            CuePoint::DROP
        } else {
            CuePoint::BREAK
        },
        ..cue(&format!("auto: {word}"), start_s, Some(slot))
    }
}

fn start(start_s: f64, kind: PartKind) -> Section {
    Section {
        start_s,
        name: crate::track_sections::word(kind).to_owned(),
        kind: Some(kind),
        cue: None,
    }
}

fn intro_build_drop() -> [Section; 3] {
    [
        start(0.0, PartKind::Intro),
        start(32.0, PartKind::Build),
        start(64.0, PartKind::Drop),
    ]
}

fn hotcues(cues: &[CuePoint]) -> Vec<(Option<u8>, &str, f64)> {
    let mut on: Vec<(Option<u8>, &str, f64)> = cues
        .iter()
        .filter(|c| c.hotcue.is_some())
        .map(|c| (c.hotcue, c.name.as_str(), c.start_s))
        .collect();
    on.sort_by_key(|c| c.0);
    on
}

fn slot(slot: u8, start_s: Option<f64>, taken_back: bool) -> FilledSlot {
    FilledSlot {
        slot,
        start_s,
        taken_back,
    }
}

#[test]
fn a_track_with_its_own_hotcues_is_left_alone() {
    let existing = [cue("Intro", 1.0, Some(0))];
    assert_eq!(plan(&existing, &intro_build_drop(), 120.0, &[]), None);
    assert!(has_own_hotcues(&existing, &[]));
    assert!(!has_own_hotcues(&[old_pad("Drop", 1.0, 0)], &[]));
}

#[test]
fn a_hotcue_is_auto_while_it_keeps_the_filling_s_name() {
    let drop = name("Drop");
    assert_eq!(drop, "auto: Drop");
    assert!(is_auto(&cue(&drop, 1.0, Some(0))));
    assert!(is_auto(&cue("auto: Riser", 1.0, Some(2))), "a later kind");
    assert!(!is_auto(&cue("Drop", 1.0, Some(0))), "renamed by the user");
    assert!(!is_auto(&cue("", 1.0, Some(0))), "set by hand");
    assert!(!is_auto(&cue("Auto: Drop", 1.0, Some(0))));
    assert!(!is_auto(&cue(&drop, 1.0, None)), "taken off its pad");
}

#[test]
fn a_section_cue_moved_retyped_or_coloured_is_the_users() {
    let memory = [slot(0, Some(64.0), false), slot(3, Some(96.0), false)];
    let pad = old_pad("Drop", 64.0, 0);
    assert!(untouched(&pad, &memory), "where the filling put it");
    assert!(untouched(&pad, &[]), "never filled: nothing to compare");
    let section = CuePoint {
        kind: CuePoint::SECTION,
        ..pad.clone()
    };
    assert!(untouched(&section, &memory), "a section start");
    let moved = CuePoint {
        start_s: 66.0,
        ..pad.clone()
    };
    assert!(!untouched(&moved, &memory), "moved in time");
    let other_pad = CuePoint {
        hotcue: Some(5),
        ..pad.clone()
    };
    assert!(!untouched(&other_pad, &memory), "moved to another pad");
    let coloured = CuePoint {
        color: Some("#FF0000".into()),
        ..pad.clone()
    };
    assert!(!untouched(&coloured, &memory));
    let looped = CuePoint {
        kind: CuePoint::LOOP,
        ..pad.clone()
    };
    assert!(!untouched(&looped, &memory), "made another type");
    let renamed = CuePoint {
        name: "Big drop".into(),
        ..pad.clone()
    };
    assert!(!untouched(&renamed, &memory));
    let given_back = [slot(0, Some(64.0), true)];
    assert!(!untouched(&pad, &given_back), "a slot the user took back");
}

#[test]
fn section_starts_fill_the_free_slots_in_time_order_named_after_them() {
    let cues = plan(&[], &intro_build_drop(), 120.0, &[]).unwrap();
    assert_eq!(
        hotcues(&cues),
        [
            (Some(0), "auto: Intro", 0.0),
            (Some(1), "auto: Build", 32.0),
            (Some(2), "auto: Drop", 64.0)
        ]
    );
    assert!(cues.iter().all(|c| c.kind == CuePoint::SECTION));
    let mine = Section {
        name: "Horns".into(),
        kind: None,
        cue: Some(4),
        ..start(80.0, PartKind::Drop)
    };
    let cues = plan(&[], &[mine], 120.0, &[]).unwrap();
    assert_eq!(
        hotcues(&cues),
        [(Some(0), "auto: Horns", 80.0)],
        "the user's name"
    );
}

#[test]
fn earlier_drop_and_break_pads_give_way_to_the_section_starts() {
    let existing = [
        old_pad("Break", 30.0, 0),
        old_pad("Drop", 64.0, 1),
        cue("memory", 50.0, None),
    ];
    let memory = [slot(0, Some(30.0), false), slot(1, Some(64.0), false)];
    let (cues, remembered) = fill(&existing, &intro_build_drop(), 120.0, &memory);
    let cues = cues.unwrap();
    assert_eq!(
        hotcues(&cues),
        [
            (Some(0), "auto: Intro", 0.0),
            (Some(1), "auto: Build", 32.0),
            (Some(2), "auto: Drop", 64.0)
        ]
    );
    assert!(cues.iter().any(|c| c.name == "memory"), "plain cues stay");
    assert_eq!(
        remembered,
        [
            slot(0, Some(0.0), false),
            slot(1, Some(32.0), false),
            slot(2, Some(64.0), false)
        ]
    );
    assert_eq!(
        fill(&cues, &intro_build_drop(), 120.0, &remembered),
        (None, remembered)
    );
}

#[test]
fn an_earlier_pad_the_user_renamed_or_moved_stays() {
    let renamed = CuePoint {
        name: "Big drop".into(),
        ..old_pad("Drop", 64.0, 1)
    };
    let moved = old_pad("Break", 40.0, 2);
    let existing = [old_pad("Break", 30.0, 0), renamed.clone(), moved.clone()];
    let memory = [
        slot(0, Some(30.0), false),
        slot(1, Some(64.0), false),
        slot(2, Some(36.0), false),
    ];
    let (cues, remembered) = fill(&existing, &intro_build_drop(), 120.0, &memory);
    let cues = cues.unwrap();
    assert!(cues.contains(&renamed) && cues.contains(&moved));
    // The drop at 64 s is the user's renamed pad now: within a beat of it,
    // it gets no pad of its own.
    assert_eq!(
        hotcues(&cues),
        [
            (Some(0), "auto: Intro", 0.0),
            (Some(1), "Big drop", 64.0),
            (Some(2), "auto: Break", 40.0),
            (Some(3), "auto: Build", 32.0),
        ]
    );
    assert!(
        remembered.contains(&slot(2, Some(36.0), true)),
        "taken back"
    );
    assert_eq!(fill(&cues, &intro_build_drop(), 120.0, &remembered).0, None);
}

#[test]
fn a_track_without_section_starts_keeps_its_pads() {
    let existing = [old_pad("Drop", 64.0, 0)];
    let memory = [slot(0, Some(64.0), false)];
    let (cues, remembered) = fill(&existing, &[], 120.0, &memory);
    assert_eq!(cues, None);
    assert_eq!(remembered, memory);
    assert_eq!(plan(&existing, &[], 120.0, &memory), None);
}

#[test]
fn a_start_within_a_beat_of_a_kept_cue_is_dropped() {
    let existing = [cue("memory", 64.2, None)];
    // At 120 BPM a beat is half a second.
    let cues = plan(&existing, &intro_build_drop(), 120.0, &[]).unwrap();
    let starts: Vec<f64> = cues.iter().map(|c| c.start_s).collect();
    assert_eq!(starts, [64.2, 0.0, 32.0]);
}

#[test]
fn the_users_own_section_starts_get_pads_too() {
    // The user renamed the build: a section cue of theirs, off the pads.
    let theirs = CuePoint {
        kind: CuePoint::SECTION,
        ..cue("Riser", 32.0, None)
    };
    let removed = CuePoint {
        kind: CuePoint::NO_SECTION,
        ..cue("", 64.0, None)
    };
    let starts = [
        start(0.0, PartKind::Intro),
        Section {
            name: "Riser".into(),
            kind: None,
            cue: Some(1),
            ..start(32.0, PartKind::Build)
        },
    ];
    let cues = plan(&[theirs, removed], &starts, 120.0, &[]).unwrap();
    assert_eq!(
        hotcues(&cues),
        [
            (Some(0), "auto: Intro", 0.0),
            (Some(1), "auto: Riser", 32.0)
        ]
    );
}

#[test]
fn the_same_cues_again_change_nothing() {
    let first = plan(&[], &intro_build_drop(), 120.0, &[]).unwrap();
    let mut reordered = first.clone();
    reordered.reverse();
    assert_eq!(plan(&reordered, &intro_build_drop(), 120.0, &[]), None);
}

#[test]
fn filling_takes_only_the_empty_slots_and_keeps_the_users() {
    let existing = [cue("Mine", 10.0, Some(1))];
    let (cues, memory) = fill(&existing, &intro_build_drop(), 120.0, &[]);
    let cues = cues.unwrap();
    assert_eq!(
        hotcues(&cues),
        [
            (Some(0), "auto: Intro", 0.0),
            (Some(1), "Mine", 10.0),
            (Some(2), "auto: Build", 32.0),
            (Some(3), "auto: Drop", 64.0),
        ]
    );
    assert_eq!(
        memory,
        [
            slot(1, None, true),
            slot(0, Some(0.0), false),
            slot(2, Some(32.0), false),
            slot(3, Some(64.0), false),
        ]
    );
    assert_eq!(
        fill(&cues, &intro_build_drop(), 120.0, &memory),
        (None, memory)
    );
}

#[test]
fn a_section_cue_the_user_cleared_stays_gone_and_its_slot_empty() {
    let found = intro_build_drop();
    let (cues, memory) = fill(&[], &found, 120.0, &[]);
    // The user clears the build in slot 2.
    let cleared: Vec<CuePoint> = cues
        .unwrap()
        .into_iter()
        .filter(|c| c.hotcue != Some(1))
        .collect();
    assert!(worth_filling(&cleared, &memory), "slots 4 to 8 are open");
    let (again, after) = fill(&cleared, &found, 120.0, &memory);
    assert_eq!(again, None, "the build does not come back elsewhere");
    assert!(after.contains(&slot(1, Some(32.0), true)));
    // On a grid moved by less than a beat it stays gone too.
    let moved: Vec<Section> = found
        .iter()
        .map(|s| Section {
            start_s: s.start_s + 0.1,
            ..s.clone()
        })
        .collect();
    let (cues, _) = fill(&cleared, &moved, 120.0, &after);
    assert_eq!(
        hotcues(&cues.unwrap()),
        [(Some(0), "auto: Intro", 0.1), (Some(2), "auto: Drop", 64.1)]
    );
}

#[test]
fn a_slot_the_user_set_or_cleared_stays_theirs() {
    let found = intro_build_drop();
    let (first, memory) = fill(&[], &found[..2], 120.0, &[]);
    // The user sets a cue of their own over the intro in slot 1.
    let mut edited = first.unwrap();
    let at = edited.iter().position(|c| c.hotcue == Some(0)).unwrap();
    edited[at] = cue("Mine", 5.0, Some(0));
    assert_eq!(taken_back(&edited, &memory), [slot(0, Some(0.0), true)]);
    let (none, after) = fill(&edited, &found[..2], 120.0, &memory);
    assert_eq!(none, None, "the intro does not come back elsewhere");
    // Their cue goes too: the slot stays empty.
    edited.remove(at);
    let (none, later) = fill(&edited, &found[..2], 120.0, &after);
    assert_eq!(none, None);
    assert_eq!(later, after);
}

#[test]
fn filling_moves_section_cues_when_the_map_moves() {
    let (cues, memory) = fill(&[], &[start(64.0, PartKind::Drop)], 120.0, &[]);
    let (again, _) = fill(
        &cues.unwrap(),
        &[start(66.0, PartKind::Drop)],
        120.0,
        &memory,
    );
    assert_eq!(hotcues(&again.unwrap()), [(Some(0), "auto: Drop", 66.0)]);
}

#[test]
fn nothing_to_fill_when_every_slot_is_the_users() {
    let full: Vec<CuePoint> = (0..HOTCUES as u8)
        .map(|s| cue("Mine", f64::from(s), Some(s)))
        .collect();
    assert!(!worth_filling(&full, &[]));
    assert!(worth_filling(&full[1..], &[]));
    let cleared = [slot(0, None, true)];
    assert!(!worth_filling(&full[1..], &cleared));
    assert!(worth_filling(&[old_pad("Drop", 1.0, 0)], &[]));
}

#[test]
fn asking_for_section_cues_gives_back_what_was_taken() {
    let cues = plan(&[], &[start(64.0, PartKind::Drop)], 120.0, &[]).unwrap();
    assert_eq!(asked_for(&cues), [slot(0, Some(64.0), false)]);
}

fn kinds(picked: &[&Section]) -> Vec<Option<PartKind>> {
    picked.iter().map(|s| s.kind).collect()
}

#[test]
fn with_more_starts_than_pads_the_ones_that_matter_most_stay() {
    use PartKind::{Break, Build, Down, Drop, Groove, Intro, Outro};
    let map = [
        Intro, Groove, Build, Drop, Down, Build, Drop, Down, Build, Drop, Drop, Outro,
    ];
    let starts: Vec<Section> = (0u32..)
        .zip(map)
        .map(|(i, k)| start(f64::from(i) * 16.0, k))
        .collect();
    let picked = pick(&starts, HOTCUES);
    assert_eq!(picked.len(), HOTCUES);
    assert!(
        picked.windows(2).all(|w| w[0].start_s < w[1].start_s),
        "time order"
    );
    // Out first: the drop right after a drop, then the third build and
    // drop, then the second build (a build ranks below a drop and a
    // breakdown). Every kind keeps its first start.
    assert_eq!(
        kinds(&picked),
        [Intro, Groove, Build, Drop, Down, Drop, Down, Outro].map(Some)
    );
    // Room for all: every start, as it is.
    assert_eq!(pick(&starts[..5], HOTCUES).len(), 5);
    // Short of room, a drop stays before a break or a groove.
    let few = [start(0.0, Groove), start(8.0, Break), start(16.0, Drop)];
    assert_eq!(kinds(&pick(&few, 1)), [Some(Drop)]);
    assert_eq!(kinds(&pick(&few, 2)), [Some(Break), Some(Drop)]);
}

#[test]
fn no_more_cues_than_slots() {
    let starts: Vec<Section> = (0..12)
        .zip(PartKind::ALL.iter().cycle())
        .map(|(i, &k)| start(f64::from(i) * 30.0, k))
        .collect();
    assert_eq!(plan(&[], &starts, 120.0, &[]).unwrap().len(), HOTCUES);
}

fn look_job(track: i64) -> Job {
    (
        track,
        PathBuf::from(format!("/nonexistent/{track}.wav")),
        TempoMap::constant(120.0, 0.0).unwrap(),
    )
}

/// What the queue gives back within a few seconds, at least `n`.
fn found(jobs: &mut SectionJobs, n: usize) -> Vec<Found> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut found = Vec::new();
    while found.len() < n && std::time::Instant::now() < deadline {
        found.extend(jobs.poll());
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    found
}

#[test]
fn the_detection_counts_its_tracks_waits_while_held_and_stops() {
    let ctx = eframe::egui::Context::default();
    let mut jobs = SectionJobs::default();
    let name = |t: i64| format!("#{t}");
    assert!(jobs.job(&name).is_none(), "idle");
    jobs.hold.set(true);
    jobs.add(vec![look_job(1), look_job(2)], vec![], Purpose::Store, &ctx);
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(jobs.poll().is_empty(), "held: nothing looked at");
    let bar = jobs.job(&name).expect("it shows while held");
    assert_eq!((bar.done, bar.total), (0, Some(2)));
    assert!(bar.stoppable);
    jobs.cancel();
    assert!(jobs.job(&name).is_none(), "stopped: nothing waits");
    jobs.hold.set(false);
    jobs.add(vec![look_job(3)], vec![], Purpose::Store, &ctx);
    let done = found(&mut jobs, 1);
    assert_eq!(done.iter().map(|f| f.track).collect::<Vec<_>>(), [3]);
    assert!(done[0].sections.is_err(), "no such file");
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(jobs.poll().is_empty(), "the stopped tracks never come");
    assert!(jobs.job(&name).is_none(), "finished");
}

#[test]
fn while_a_deck_plays_a_track_waits_for_its_turn() {
    let ctx = eframe::egui::Context::default();
    let mut jobs = SectionJobs::default();
    jobs.pace.set(true);
    let other = jobs.pace.turn();
    jobs.add(vec![look_job(4)], vec![], Purpose::Store, &ctx);
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(jobs.poll().is_empty(), "another track holds the one turn");
    assert!(jobs.job(&|t| t.to_string()).is_some_and(|b| b.paced));
    drop(other);
    assert_eq!(found(&mut jobs, 1)[0].track, 4, "its turn came");
}
