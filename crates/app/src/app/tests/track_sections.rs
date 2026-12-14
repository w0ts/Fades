//! Track sections through the whole app: the map the analysis kept shows
//! on the deck (tags with names, bar numbers, the bars to the next
//! section); a section the user edits is theirs while the others follow the
//! analysis; a removed one stays removed until the user brings the removed
//! ones back; any stems the track gets bring a new map; a track without a
//! map gets one when it loads.

use std::path::PathBuf;

use fades_analysis::section_map::PartKind;
use fades_library::CuePoint;
use fades_library::automatic_cues::{AutomaticCue, AutomaticCues};

use super::cues::{click, frame_with, texts};
use super::{Harness, RATE, write_wav};
use crate::cue_list::CueEdit;

/// The test track's length.
const SECONDS: usize = 20;

/// A found section as the library keeps it, found from the mix.
fn found_section(start_s: f64, kind: PartKind) -> AutomaticCue {
    AutomaticCue {
        start_s,
        kind: crate::track_sections::SECTION.into(),
        name: Some(kind.key().into()),
        strength: 0.0,
    }
}

/// A twenty-second track with a 120 BPM grid from 0 s (a bar is 2 s) and a
/// map found from its mix: intro, build at bar 5, drop at bar 8. Not
/// loaded.
pub(super) fn track_with_map(h: &mut Harness) -> i64 {
    let path = write_wav(&h.dir, "twenty", &vec![0i16; 2 * RATE as usize * SECONDS]);
    let id = h.app.browser.add_files(&[path])[0];
    let lib = h.app.browser.library().unwrap();
    let grid = fades_library::AnalysisUpdate {
        bpm: Some(120.0),
        grid_anchor_s: Some(0.0),
        ..fades_library::AnalysisUpdate::default()
    };
    lib.save_analysis(id, &grid).unwrap();
    let found = AutomaticCues {
        grid: Some((120.0, 0.0)),
        map: None,
        cues: vec![
            found_section(0.0, PartKind::Intro),
            found_section(8.0, PartKind::Build),
            found_section(14.0, PartKind::Drop),
        ],
    };
    lib.save_automatic_cues(id, &found).unwrap();
    h.app.browser.refresh_track(id);
    id
}

/// Loads track `id` on deck A, with its grid.
pub(super) fn load(h: &mut Harness, id: i64) {
    h.app.load_from_library(0, id);
    h.until("deck A loads", |app| app.decks[0].track_id() == Some(id));
    h.until_engine("the engine has the track and its grid", |state| {
        state.decks[0].loaded && state.decks[0].grid.is_some()
    });
}

/// [`track_with_map`], loaded on deck A with its map shown.
fn loaded_with_map(h: &mut Harness) -> i64 {
    let id = track_with_map(h);
    load(h, id);
    h.until("deck A shows the map", |app| {
        app.decks[0].section_starts().len() == 3
    });
    id
}

/// The track's sections of the user's own as stored (the pads filled from
/// the map left aside).
fn section_cues(h: &Harness, id: i64) -> Vec<(f64, String)> {
    h.app
        .browser
        .library_cues(id)
        .into_iter()
        .filter(|c| c.kind == CuePoint::SECTION && !crate::section_cues::is_auto(c))
        .map(|c| (c.start_s, c.name))
        .collect()
}

/// The track's removed-section marks as stored.
fn removed(h: &Harness, id: i64) -> Vec<f64> {
    h.app
        .browser
        .library_cues(id)
        .into_iter()
        .filter(|c| c.kind == CuePoint::NO_SECTION)
        .map(|c| c.start_s)
        .collect()
}

/// The sections deck A shows, each with whether it is the user's.
fn shown(h: &Harness) -> Vec<(f64, String, bool)> {
    h.app.decks[0]
        .section_starts()
        .into_iter()
        .map(|s| (s.start_s, s.name, s.cue.is_some()))
        .collect()
}

fn owned(at: f64, name: &str, mine: bool) -> (f64, String, bool) {
    (at, name.to_owned(), mine)
}

/// The analysis looks at the track again and finds `map`.
fn found_again(h: &mut Harness, id: i64, map: &[(f64, PartKind)]) {
    let found = AutomaticCues {
        grid: Some((120.0, 0.0)),
        map: None,
        cues: map
            .iter()
            .map(|&(at, kind)| found_section(at, kind))
            .collect(),
    };
    let lib = h.app.browser.library().unwrap();
    lib.save_automatic_cues(id, &found).unwrap();
    h.app.decks[0].automatic.forget();
    h.frame();
}

/// Opens the menu of the found section shown at `index`: its cue's id.
fn open_found(h: &mut Harness, index: usize) -> u32 {
    h.app.edit_found_section(0, index);
    h.frame();
    let id = h.app.decks[0].section_starts()[index]
        .cue
        .expect("a cue for the menu");
    assert_eq!(h.app.decks[0].cue_menu_for(), Some(id), "its menu opens");
    id
}

/// Where the open section menu draws "Restore found sections".
fn restore_button(h: &mut Harness) -> eframe::egui::Rect {
    let shapes = frame_with(h, Vec::new());
    texts(&shapes)
        .into_iter()
        .find(|(t, _)| t == "Restore found sections")
        .expect("the section menu shows it")
        .1
}

/// Deletes the found section shown at `index`.
fn delete_found(h: &mut Harness, index: usize) {
    let id = open_found(h, index);
    h.app.edit_cue(0, id, &CueEdit::Delete);
}

/// Whether the stored map of `id` was found from stems.
fn map_from_stems(h: &Harness, id: i64) -> bool {
    crate::track_sections::map_from_stems(&h.app.browser.automatic_cues(id))
}

#[test]
fn a_found_map_shows_on_the_deck_with_its_names_and_the_bars_ahead() {
    let mut h = Harness::new("sections-shown");
    let id = loaded_with_map(&mut h);
    let names: Vec<String> = shown(&h).into_iter().map(|s| s.1).collect();
    assert_eq!(names, ["Intro", "Build", "Drop"]);
    let painted: Vec<String> = texts(&frame_with(&mut h, Vec::new()))
        .into_iter()
        .map(|(text, _)| text)
        .collect();
    assert!(painted.iter().any(|t| t == "Intro"), "{painted:?}");
    assert!(
        painted.iter().any(|t| t == "-4 Build"),
        "four bars to the build beside the time: {painted:?}"
    );
    assert!(
        painted.iter().any(|t| t == "1"),
        "the intro's first bar is numbered"
    );
    assert_eq!(section_cues(&h, id), []);
}

#[test]
fn an_edited_section_is_the_users_and_the_others_follow_the_analysis() {
    let mut h = Harness::new("sections-per-section");
    let id = loaded_with_map(&mut h);
    let drop = open_found(&mut h, 2);
    assert_eq!(section_cues(&h, id), [], "not kept before an edit");
    h.app.edit_cue(0, drop, &CueEdit::Rename("Chorus".into()));
    assert_eq!(section_cues(&h, id), [(14.0, "Chorus".to_owned())]);
    // The analysis finds another map: the others follow it, the renamed
    // section stays, and a found one within a bar of it yields.
    found_again(
        &mut h,
        id,
        &[
            (0.0, PartKind::Intro),
            (4.0, PartKind::Groove),
            (15.5, PartKind::Drop),
            (18.0, PartKind::Outro),
        ],
    );
    assert_eq!(
        shown(&h),
        [
            owned(0.0, "Intro", false),
            owned(4.0, "Groove", false),
            owned(14.0, "Chorus", true),
            owned(18.0, "Outro", false)
        ]
    );
}

#[test]
fn a_found_sections_menu_closed_untouched_leaves_it_the_analysiss() {
    let mut h = Harness::new("sections-menu-untouched");
    let id = loaded_with_map(&mut h);
    open_found(&mut h, 1);
    h.press_key(eframe::egui::Key::Escape);
    h.frame();
    assert_eq!(h.app.decks[0].cue_menu_for(), None);
    assert!(
        h.app.decks[0]
            .cues()
            .unwrap()
            .entries()
            .all(|(_, c)| c.kind != CuePoint::SECTION),
        "the cue made for the menu went again"
    );
    assert_eq!(section_cues(&h, id), []);
    assert!(shown(&h).iter().all(|s| !s.2));
}

#[test]
fn a_deleted_found_section_stays_deleted_when_the_track_is_looked_at_again() {
    let mut h = Harness::new("sections-delete");
    let id = loaded_with_map(&mut h);
    delete_found(&mut h, 1);
    assert_eq!(removed(&h, id), [8.0], "a mark where the build was");
    assert_eq!(section_cues(&h, id), []);
    assert_eq!(
        shown(&h),
        [owned(0.0, "Intro", false), owned(14.0, "Drop", false)]
    );
    // Found again off by less than a bar: still hidden.
    found_again(
        &mut h,
        id,
        &[
            (0.0, PartKind::Intro),
            (9.5, PartKind::Build),
            (14.0, PartKind::Drop),
        ],
    );
    assert_eq!(
        shown(&h),
        [owned(0.0, "Intro", false), owned(14.0, "Drop", false)]
    );
    // The mark is no cue: not among the deck's marks.
    let marks = crate::cue_look::marks(h.app.decks[0].cues(), &Default::default());
    assert!(marks.iter().all(|m| (m.start_s - 8.0).abs() > 1e-9));
}

#[test]
fn restore_found_sections_brings_the_removed_ones_back_in_one_undo_step() {
    let mut h = Harness::new("sections-restore");
    let id = loaded_with_map(&mut h);
    // Nothing removed yet: the button shows, greyed, and does nothing.
    open_found(&mut h, 1);
    let button = restore_button(&mut h);
    click(
        &mut h,
        button.center(),
        eframe::egui::PointerButton::Primary,
    );
    h.frame();
    assert!(h.app.decks[0].cue_menu_for().is_some(), "still open");
    h.press_key(eframe::egui::Key::Escape);
    h.frame();
    assert_eq!(section_cues(&h, id), []);
    delete_found(&mut h, 1);
    // A section of the user's own stays through the restore.
    let intro = open_found(&mut h, 0);
    h.app.edit_cue(0, intro, &CueEdit::Rename("Opening".into()));
    assert_eq!(removed(&h, id), [8.0]);
    // From the menu of a found section: the drop.
    open_found(&mut h, 1);
    let button = restore_button(&mut h);
    click(
        &mut h,
        button.center(),
        eframe::egui::PointerButton::Primary,
    );
    h.frame();
    assert!(removed(&h, id).is_empty(), "the mark went");
    assert_eq!(
        section_cues(&h, id),
        [(0.0, "Opening".to_owned())],
        "the user's own section stays; the drop opened for the menu is not kept"
    );
    assert_eq!(
        shown(&h),
        [
            owned(0.0, "Opening", true),
            owned(8.0, "Build", false),
            owned(14.0, "Drop", false)
        ]
    );
    h.app.undo();
    h.frame();
    assert_eq!(removed(&h, id), [8.0], "one undo brings the mark back");
    assert_eq!(section_cues(&h, id), [(0.0, "Opening".to_owned())]);
}

#[test]
fn a_moved_found_section_leaves_its_old_place_empty() {
    let mut h = Harness::new("sections-move");
    let id = loaded_with_map(&mut h);
    let build = open_found(&mut h, 1);
    h.app.edit_cue(0, build, &CueEdit::MoveTo(11.0));
    assert_eq!(section_cues(&h, id), [(11.0, "Build".to_owned())]);
    assert_eq!(removed(&h, id), [8.0]);
    assert_eq!(
        shown(&h),
        [
            owned(0.0, "Intro", false),
            owned(11.0, "Build", true),
            owned(14.0, "Drop", false)
        ]
    );
}

#[test]
fn a_cue_made_a_section_stands_for_the_found_one_near_it() {
    let mut h = Harness::new("sections-new-cue");
    let id = loaded_with_map(&mut h);
    let mine = h.app.decks[0].cues_mut().unwrap().add(CuePoint {
        kind: CuePoint::CUE,
        name: "Vocal".into(),
        start_s: 9.0,
        len_s: 0.0,
        hotcue: None,
        display_order: 0,
        repeats: -1,
        color: None,
    });
    h.app
        .edit_cue(0, mine, &CueEdit::Type(fades_engine::CueKind::Section));
    assert_eq!(section_cues(&h, id), [(9.0, "Vocal".to_owned())]);
    assert!(removed(&h, id).is_empty(), "nothing was taken away");
    assert_eq!(
        shown(&h),
        [
            owned(0.0, "Intro", false),
            owned(9.0, "Vocal", true),
            owned(14.0, "Drop", false)
        ]
    );
}

#[test]
fn separated_stems_bring_a_new_map_and_the_users_sections_stay() {
    let mut h = Harness::new("sections-stems");
    let id = loaded_with_map(&mut h);
    let drop = open_found(&mut h, 2);
    h.app.edit_cue(0, drop, &CueEdit::Rename("Chorus".into()));
    delete_found(&mut h, 1);
    assert!(!map_from_stems(&h, id));
    let place = stems_for(&mut h, id);
    h.app
        .browser
        .stem_jobs()
        .finished(crate::stem_jobs::Finished::Separated {
            track: id,
            result: Ok(place),
            refresh: false,
        });
    h.app.browser.collect_stems();
    h.until("the map is found again from the stems", |app| {
        crate::track_sections::map_from_stems(&app.browser.automatic_cues(id))
    });
    assert_eq!(section_cues(&h, id), [(14.0, "Chorus".to_owned())]);
    assert_eq!(removed(&h, id), [8.0], "the removed mark stays");
}

#[test]
fn stems_found_when_the_track_loads_bring_a_new_map() {
    // Stems that came another way (synced from another device, shared,
    // put beside the track): there when the track loads, while its map
    // was found from the mix.
    let mut h = Harness::new("sections-stems-on-load");
    let id = track_with_map(&mut h);
    stems_for(&mut h, id);
    load(&mut h, id);
    h.until("the map is found again from the stems", |app| {
        crate::track_sections::map_from_stems(&app.browser.automatic_cues(id))
    });
}

/// Four steady tones as a stem file, as long as the test track.
fn encoded_tones() -> fades_formats::bstem::StemFile {
    let tone = |hz: f32| -> Vec<f32> {
        (0..RATE as usize * SECONDS)
            .flat_map(|i| {
                let v = (i as f32 * hz * std::f32::consts::TAU / RATE as f32).sin() * 0.25;
                [v, v]
            })
            .collect()
    };
    let stems = [220.0, 330.0, 440.0, 550.0].map(tone);
    fades_encode::encode(
        RATE,
        std::array::from_fn(|s| stems[s].as_slice()),
        &fades_separate::separation(),
        &mut |_| {},
    )
    .unwrap()
}

/// Writes stems of four steady tones for `id` (the track of
/// [`track_with_map`]) where the app finds them: the file.
pub(super) fn stems_for(h: &mut Harness, id: i64) -> PathBuf {
    let file = h.dir.join("twenty.wav");
    let hash = fades_library::storage::track_hash(None, &file).unwrap();
    let lib = h.app.browser.library().unwrap();
    lib.set_stem_hash(id, Some(hash)).unwrap();
    h.app.browser.refresh_track(id);
    let place = fades_library::storage::own_stem_file(&h.dir.join("Stems"), hash);
    std::fs::create_dir_all(place.parent().unwrap()).unwrap();
    std::fs::write(&place, encoded_tones().to_bytes().unwrap()).unwrap();
    h.frame();
    place
}

#[test]
fn a_track_without_a_map_gets_one_when_it_loads() {
    let mut h = Harness::new("sections-on-load");
    // Twenty seconds at 480 BPM: forty bars, enough for a map.
    let path = write_wav(&h.dir, "twenty", &vec![0i16; 2 * RATE as usize * 20]);
    let id = h.app.browser.add_files(&[path])[0];
    let lib = h.app.browser.library().unwrap();
    let grid = fades_library::AnalysisUpdate {
        bpm: Some(480.0),
        grid_anchor_s: Some(0.0),
        ..fades_library::AnalysisUpdate::default()
    };
    lib.save_analysis(id, &grid).unwrap();
    // Drops and breaks found before sections were: no map.
    let found = AutomaticCues {
        grid: Some((480.0, 0.0)),
        map: None,
        cues: Vec::new(),
    };
    lib.save_automatic_cues(id, &found).unwrap();
    h.app.browser.refresh_track(id);
    h.app.settings.fill_hotcues = false;
    h.app.load_from_library(0, id);
    h.until("the map is found and kept", |app| {
        app.browser
            .automatic_cues(id)
            .iter()
            .any(crate::track_sections::is_section)
    });
    h.until("deck A shows it", |app| {
        !app.decks[0].section_starts().is_empty()
    });
}

#[test]
fn the_tint_preference_is_off_by_default() {
    let h = Harness::new("sections-tint");
    assert!(!h.app.settings.tint_by_section);
}
