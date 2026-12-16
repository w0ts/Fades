//! The move of the files in the app: from the setup's last page to the
//! result, back again, and on after the app was closed in the middle.

use std::path::{Path, PathBuf};

use super::Harness;
use super::layout::themed;
use super::setup::{fresh, looked, press, shows, write};
use crate::app::storage_move::Moving;
use crate::browser::Browser;
use crate::collections::Collections;
use crate::setup::Who;
use crate::setup::move_view::Action;
use crate::storage::folders::with_root;
use crate::storage::root::{MoveState, RootKind};
use fades_library::Library;

/// An app with a recording, and a track in a folder Fades made for Techno.
fn with_files(name: &str) -> Harness {
    let mut h = fresh(themed(name));
    let home = h.app.setup.env.root.clone();
    write(&home.join("Recordings/night.wav"), 2000);
    write(&home.join("Techno/one.mp3"), 1000);
    let file = h.dir.join("library.sqlite");
    let mut lib = Library::open(&file).expect("a library");
    lib.add_file(&home.join("Techno").join("one.mp3"))
        .expect("added");
    drop(lib);
    h.app.browser = Browser::in_file(&file);
    h.app.setup.env.library = Some(file);
    h.app.setup.env.logs = h.dir.join("music-move");
    h.app.settings.recordings_dir = home.join("Recordings");
    let collections = Collections::from_folders(Vec::new())
        .with_identities()
        .and_then(|c| c.adopted("t", "Techno", 1, home.join("Techno")));
    h.app.set_collections(collections.expect("a collection"));
    h.app.browser.refresh();
    h
}

/// Where the one track's file is.
fn track(h: &mut Harness) -> PathBuf {
    let lib = h.app.browser.library().expect("a library");
    PathBuf::from(&lib.tracks().expect("tracks")[0].path)
}

/// The place `folder` is chosen for the files there are.
fn choose(h: &mut Harness, folder: &Path) {
    h.app.settings = with_root(&h.app.settings, folder, RootKind::Custom);
    let collections = h.app.settings.collections.clone();
    h.app.browser.set_collections(collections);
    h.app.settings.storage_move = MoveState::Offered;
}

/// The import is ended by the frames of the page that waits for it.
#[test]
fn a_move_waits_for_the_folder_import_and_then_begins() {
    let mut h = with_files("move-import");
    let home = h.app.setup.env.root.clone();
    for n in 0..3 {
        write(&home.join(format!("Techno/new {n}.mp3")), 1000);
    }
    let new = h.dir.join("drive");
    choose(&mut h, &new);
    h.app.browser.import_folders(vec![home.join("Techno")]);
    h.app.move_files_offered();
    h.frame();
    let Moving::Waits(_, busy) = &h.app.moving else {
        panic!("it does not wait: {:?}", h.app.moving);
    };
    assert!(busy[0].starts_with("Importing music folders"), "{busy:?}");
    over(&mut h);
    assert_eq!(h.app.browser.running_tasks(), Vec::<&str>::new());
    let lib = h.app.browser.library().expect("a library");
    let rows = lib.tracks().expect("tracks");
    assert_eq!(rows.len(), 4, "the new ones are in");
    assert!(rows.iter().all(|r| Path::new(&r.path).starts_with(&new)));
}

fn over(h: &mut Harness) {
    h.until("the move ends", |app| matches!(app.moving, Moving::Over(_)));
}

#[test]
fn the_setup_ends_with_the_move_and_it_can_be_undone() {
    let mut h = with_files("move-setup");
    let home = h.app.setup.env.root.clone();
    let new = h.dir.join("drive");
    h.app.open_setup(Who::New);
    let picked = new.clone();
    h.app
        .with_setup(|open| open.root.picked(RootKind::Custom, picked));
    looked(&mut h);
    assert!(shows(
        &mut h,
        "every copy is checked before the old file goes"
    ));
    press(&mut h, "Continue");
    press(&mut h, "Skip");
    press(&mut h, "Skip");
    assert!(shows(
        &mut h,
        "2 files move there. You can undo it for a week."
    ));
    press(&mut h, "Open Fades");
    assert!(!h.app.moving.is_idle(), "it begins");
    over(&mut h);
    assert!(shows(&mut h, "2 files moved."));
    let one = new.join("Techno/Unknown Artist/Singles/one.mp3");
    assert_eq!(track(&mut h), one);
    assert!(one.is_file() && new.join("Recordings/night.wav").is_file());
    assert!(matches!(h.app.settings.storage_move, MoveState::Done(_)));
    assert!(!h.app.rests_for_move(), "sharing goes on");
    let folders = h.app.settings.collections.all_folders();
    assert_eq!(folders, [new.join("Techno")]);
    assert_eq!(h.app.recordings_dir(), new.join("Recordings"));

    press(&mut h, "Undo the move");
    h.until("it goes back", |app| !matches!(app.moving, Moving::Over(_)));
    over(&mut h);
    assert!(shows(&mut h, "2 files are back."));
    assert_eq!(track(&mut h), home.join("Techno/one.mp3"));
    assert!(home.join("Recordings/night.wav").is_file());
    assert_eq!(h.app.settings.storage_move, MoveState::Never);
    assert_eq!(h.app.settings.storage_root, None);
    let folders = h.app.settings.collections.all_folders();
    assert_eq!(folders, [home.join("Techno")]);
    press(&mut h, "Open Fades");
    assert!(h.app.moving.is_idle());
}

/// The app was closed while files moved: sharing rests and new files are not
/// looked for until the next start has ended the move.
#[test]
fn a_move_cut_short_goes_on_at_the_next_start_before_anything_else() {
    let mut h = with_files("move-resume");
    let new = h.dir.join("drive");
    choose(&mut h, &new);
    h.app.move_files_offered();
    h.until("the first file may move", |app| {
        matches!(app.settings.storage_move, MoveState::Running(_))
    });
    // What the disk has then, taken up by an app that starts.
    let settings = h.app.settings.clone();
    over(&mut h);
    press(&mut h, "Open Fades");
    h.app.settings = settings;
    assert!(h.app.rests_for_move(), "before the first frame too");
    assert!(crate::app::storage_move::goes_on(
        &h.app.settings.storage_move
    ));
    h.app.music_folder.import_waits = true;
    h.app.resume_move();
    h.frame();
    over(&mut h);
    assert!(!h.app.music_folder.import_waits, "now they are looked for");
    assert!(matches!(h.app.settings.storage_move, MoveState::Done(_)));
    assert!(track(&mut h).starts_with(&new) && track(&mut h).is_file());
}

#[test]
fn not_now_leaves_it_to_be_asked_for_in_the_preferences() {
    let mut h = with_files("move-not-now");
    let old = track(&mut h);
    let new = h.dir.join("drive");
    choose(&mut h, &new);
    h.app.move_files_offered();
    h.app.move_pressed(Action::Stop);
    assert!(h.app.moving.is_idle());
    assert_eq!(h.app.settings.storage_move, MoveState::Offered);
    assert_eq!(track(&mut h), old);
    h.app.move_pressed(Action::Rest);
    over(&mut h);
    assert!(track(&mut h).starts_with(&new));
}

/// Closed before it began: the next start asks, with the same answer ticked.
#[test]
fn a_move_that_never_began_is_asked_about_at_the_next_start() {
    let mut h = with_files("move-asked-again");
    let old = track(&mut h);
    let new = h.dir.join("drive");
    choose(&mut h, &new);
    h.app.setup.env.places.stay = true;
    h.app.resume_move();
    assert!(!h.app.setup.is_open(), "never where files stay");
    h.app.setup.env.places.stay = false;
    h.app.resume_move();
    looked(&mut h);
    assert!(shows(&mut h, "Move them here"));
    assert_eq!(track(&mut h), old, "nothing moves before the answer");
    press(&mut h, "Continue");
    press(&mut h, "Open Fades");
    over(&mut h);
    assert!(track(&mut h).starts_with(&new));
    h.app.moving = Moving::Idle;
    h.app.resume_move();
    assert!(!h.app.setup.is_open() && h.app.moving.is_idle(), "once");
}

/// A music folder that is not there: said, and nothing is written, there or
/// anywhere else.
#[test]
fn without_its_music_folder_fades_writes_nowhere_else() {
    let mut h = with_files("move-away");
    let away = h.dir.join("unplugged").join("Fades");
    choose(&mut h, &away);
    h.app.settings.storage_move = MoveState::Declined;
    let before = h.dir.join("home");
    let count = |dir: &Path| walkdir(dir).len();
    let files = count(&before);
    h.app.toggle_recording();
    assert!(!h.app.recorder.recording());
    h.frame();
    assert_eq!(count(&before), files);
    assert!(!away.exists(), "never made where its drive should be");
    let text = crate::storage::folders::ready(&h.app.settings).expect_err("away");
    assert!(text.contains("Fades is not there"), "{text}");
}

fn walkdir(dir: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    entries
        .flat_map(|e| {
            let path = e.path();
            if path.is_dir() {
                walkdir(&path)
            } else {
                vec![path]
            }
        })
        .collect()
}
