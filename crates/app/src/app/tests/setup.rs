//! The setup in the app: for whom it opens, what its buttons do and keep,
//! and (opt-in) pictures of every step.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::Harness;
use super::cues::click;
use super::layout::{frame_with_texts, themed};
use crate::device_test::performance::fetch::tests::Fake;
use crate::device_test::performance::flow::{Fetch, Model, ModelRow};
use crate::setup::{Step, Who};
use crate::storage::root::{MoveState, RootKind};
use eframe::egui;

mod pictures;

/// Rows with made-up sizes: what is on this machine's disk must not matter.
fn models(fetch: Fetch) -> Vec<ModelRow> {
    [
        (Model::StemFast, 86),
        (Model::StemBest, 172),
        (Model::CoreMl, 79),
        (Model::Beat, 11),
        (Model::Sound, 40),
    ]
    .map(|(model, mb)| ModelRow {
        model,
        size_mb: Some(mb),
        fetch,
    })
    .to_vec()
}

fn none_there() -> Vec<ModelRow> {
    models(Fetch::Missing)
}

fn all_there() -> Vec<ModelRow> {
    models(Fetch::Installed)
}

/// An app whose setup knows the folders of `h.dir` alone, nothing
/// downloaded, nothing tested.
pub(super) fn fresh(mut h: Harness) -> Harness {
    let home = h.dir.join("home");
    let root = home.join("Music").join("Fades");
    let env = &mut h.app.setup.env;
    env.places.homes = vec![root.clone()];
    env.places.imports = home.join("Documents").join("Imported");
    env.home = home;
    env.root = root;
    env.models = none_there;
    h.app.device_test.setup.fetcher = Some(Arc::new(Fake { fail: Vec::new() }));
    h
}

pub(super) fn write(path: &Path, bytes: usize) {
    std::fs::create_dir_all(path.parent().expect("a parent")).expect("made");
    std::fs::write(path, vec![7; bytes]).expect("written");
}

fn shown(h: &mut Harness) -> Vec<String> {
    frame_with_texts(h).into_iter().map(|(t, _)| t).collect()
}

pub(super) fn shows(h: &mut Harness, text: &str) -> bool {
    shown(h).iter().any(|t| t.contains(text))
}

/// Presses the text that starts with `label`.
pub(super) fn press(h: &mut Harness, label: &str) {
    let texts = frame_with_texts(h);
    let (_, rect) = texts
        .iter()
        .find(|(t, _)| t == label)
        .unwrap_or_else(|| panic!("no {label} in {texts:?}"));
    click(h, rect.center(), egui::PointerButton::Primary);
    h.frame();
}

fn step(h: &Harness) -> Option<Step> {
    h.app.setup.view().expect("the setup is open").step()
}

/// The files were looked at.
pub(super) fn looked(h: &mut Harness) {
    h.until("the files are looked at", |app| {
        app.setup.view().is_some_and(|o| o.root.checked().is_some())
    });
}

#[test]
fn a_first_start_opens_the_setup_and_not_preferences() {
    let mut h = fresh(themed("setup-first"));
    h.app.device_test.store.offered = false;
    h.app.setup.launched = Some(true);
    for _ in 0..60 {
        h.frame();
    }
    assert_eq!(step(&h), Some(Step::Root));
    assert!(!h.app.prefs.open);
    assert!(shows(&mut h, "1 of 3"));
}

#[test]
fn a_person_who_used_fades_before_sees_only_what_is_new() {
    let mut h = fresh(themed("setup-existing"));
    h.app.setup.env.models = all_there;
    h.app.setup.launched = Some(false);
    h.frame();
    assert_eq!(step(&h), Some(Step::Root));
    assert!(shows(&mut h, "1 of 2"), "the folder and the test");

    let mut again = fresh(themed("setup-seen"));
    again.app.settings.setup.seen = crate::setup::VERSION;
    again.app.setup.launched = Some(false);
    again.frame();
    assert!(!again.app.setup.is_open(), "once");
}

#[test]
fn run_setup_again_is_in_the_general_preferences() {
    let mut h = fresh(themed("setup-again"));
    h.app.settings.compact_hub = true;
    h.screen = egui::vec2(1180.0, 1600.0);
    h.app.settings.setup.seen = crate::setup::VERSION;
    h.app.prefs.show_page(crate::prefs::Page::General);
    h.frame();
    h.frame();
    press(&mut h, "Run Setup Again");
    assert_eq!(step(&h), Some(Step::Root));
    assert!(!h.app.prefs.open);
}

#[test]
fn going_through_keeps_the_answers() {
    let mut h = fresh(themed("setup-through"));
    let recordings = h.app.setup.env.root.join("Recordings");
    let old = recordings.join("Sets").join("night.fset");
    write(&old, 2000);
    write(&recordings.join("night.wav"), 2000);
    h.app.open_setup(Who::New);
    looked(&mut h);
    assert!(
        shows(&mut h, "1 file, "),
        "the set moves out of the recordings, which are in their place"
    );
    press(&mut h, "Continue");
    assert_eq!(
        h.app.settings.storage_root.as_ref(),
        Some(&h.app.setup.env.root)
    );
    assert_eq!(h.app.settings.storage_root_kind, RootKind::InFades);
    assert_eq!(h.app.settings.storage_move, MoveState::Offered, "asked for");

    // The models: one unticked, the others downloaded.
    assert_eq!(step(&h), Some(Step::Models));
    assert!(shows(&mut h, "388 MB in all"));
    press(&mut h, "Stems, fast");
    assert!(shows(&mut h, "302 MB in all"));
    press(&mut h, "Download");
    h.until("the models are there", |app| {
        app.device_test
            .setup
            .flow()
            .is_some_and(|f| !f.downloading())
    });
    let flow = h.app.device_test.setup.flow().expect("the models");
    assert_eq!(flow.fetch_of(Model::StemFast), Some(Fetch::Skipped));
    assert_eq!(flow.fetch_of(Model::Beat), Some(Fetch::Installed));
    // It can still be had: ticked again, the button is back.
    press(&mut h, "Stems, fast");
    assert!(shows(&mut h, "Download"));
    press(&mut h, "Stems, fast");
    press(&mut h, "Continue");

    assert_eq!(step(&h), Some(Step::Test));
    press(&mut h, "Skip");
    assert_eq!(step(&h), None, "the summary");
    assert!(shows(&mut h, "4 models on this device"));
    press(&mut h, "Open Fades");
    assert!(!h.app.setup.is_open());
    let kept = &h.app.settings.setup;
    assert_eq!(kept.seen, crate::setup::VERSION);
    assert_eq!(
        kept.done.iter().copied().collect::<Vec<_>>(),
        [Step::Root, Step::Models],
        "the skipped test is not answered"
    );
    assert!(h.app.device_test.store.offered);
    h.until("the set moved", |app| {
        matches!(app.settings.storage_move, MoveState::Done(_))
    });
    let root = h.app.setup.env.root.clone();
    assert!(!old.exists() && root.join("Sets/night.fset").is_file());
}

#[test]
fn another_folder_is_picked_and_the_move_asked_for() {
    let mut h = fresh(themed("setup-custom"));
    let old = h.app.setup.env.root.join("Recordings").join("night.wav");
    write(&old, 2000);
    h.app.open_setup(Who::New);
    looked(&mut h);
    h.app.with_setup(|open| open.root.kind = RootKind::Custom);
    let primary = |h: &mut Harness| {
        press(h, "Continue");
        step(h)
    };
    assert_eq!(primary(&mut h), Some(Step::Root), "no folder, no answer");
    let folder = h.dir.join("drive");
    let picked = folder.clone();
    h.app
        .with_setup(|open| open.root.picked(RootKind::Custom, picked));
    looked(&mut h);
    press(&mut h, "Move them here");
    press(&mut h, "Move them here");
    assert_eq!(primary(&mut h), Some(Step::Models));
    assert_eq!(h.app.settings.storage_root, Some(folder.clone()));
    assert_eq!(h.app.settings.storage_move, MoveState::Offered);
    assert!(old.exists(), "nothing moved yet");
    assert!(
        folder.join("Recordings").is_dir(),
        "it is there from now on"
    );
}

/// A folder chosen on a computer is for what comes from then on.
#[test]
fn on_a_computer_everything_there_is_stays() {
    let mut h = fresh(themed("setup-stay"));
    h.app.setup.env.places.stay = true;
    let sets = h.app.setup.env.root.join("Recordings").join("Sets");
    h.app.settings.recordings_dir = h.app.setup.env.root.join("Recordings");
    let old = sets.join("night.fset");
    write(&old, 2000);
    h.app.open_setup(Who::New);
    looked(&mut h);
    assert!(shows(&mut h, "Everything you have now stays where it is."));
    assert!(!shows(&mut h, "Move them here"));
    press(&mut h, "Continue");
    assert!(h.app.settings.storage_root.is_some());
    assert_eq!(h.app.settings.storage_move, MoveState::Never);
    press(&mut h, "Skip");
    press(&mut h, "Skip");
    press(&mut h, "Open Fades");
    h.frame();
    assert!(old.exists(), "it did not move");
    let places = crate::storage::folders::all_sets(&h.app.settings);
    assert!(places.contains(&sets), "and is still listed");
}

#[test]
fn skipping_everything_changes_nothing_but_that_it_was_seen() {
    let mut h = fresh(themed("setup-skip"));
    let before = h.app.settings.clone();
    h.app.open_setup(Who::New);
    looked(&mut h);
    for _ in 0..3 {
        press(&mut h, "Skip");
    }
    press(&mut h, "Open Fades");
    let expected = crate::Settings {
        setup: crate::setup::SetupState {
            seen: crate::setup::VERSION,
            ..before.setup.clone()
        },
        ..before
    };
    assert_eq!(h.app.settings.storage_root, None);
    assert_eq!(h.app.settings.setup, expected.setup);
}

#[test]
fn a_test_that_cannot_start_says_why() {
    let mut h = fresh(themed("setup-refused"));
    h.app.open_setup(Who::New);
    looked(&mut h);
    press(&mut h, "Skip");
    press(&mut h, "Skip");
    h.app.decks[0].live = true;
    h.frame();
    let why = crate::device_test::Refusal::AudioBusy.message();
    assert!(shows(&mut h, &why), "{:?}", shown(&mut h));
    press(&mut h, "Test");
    assert!(!h.app.device_test.running());
}

#[test]
fn a_failed_download_is_said_and_can_be_tried_again() {
    let mut h = fresh(themed("setup-failed"));
    h.app.device_test.setup.fetcher = Some(Arc::new(Fake {
        fail: vec![Model::Beat],
    }));
    h.app.open_setup(Who::New);
    press(&mut h, "Skip");
    press(&mut h, "Download");
    h.until("the downloads ended", |app| {
        app.device_test
            .setup
            .flow()
            .is_some_and(|f| !f.downloading())
    });
    assert!(shows(&mut h, "Some did not arrive"));
    assert!(shows(&mut h, "Download"));
}

/// The paths of an iPhone: made up, never shown.
fn as_ios(h: &mut Harness) {
    h.app.setup.env.ios = true;
    h.app.setup.env.places.imports_are_copies = true;
}

#[test]
fn an_iphone_offers_its_own_places_and_says_what_to_pick() {
    let mut h = fresh(themed("setup-ios"));
    as_ios(&mut h);
    h.app.open_setup(Who::New);
    looked(&mut h);
    assert!(shows(
        &mut h,
        "\u{203a} Fades. Deleted together with the app."
    ));
    press(&mut h, "Music on my iPad");
    assert!(shows(&mut h, "In Files, tap On My iPad, then Music"));
    let folder = PathBuf::from("/files/123/Music");
    h.app
        .with_setup(|open| open.root.picked(RootKind::DeviceMusic, folder));
    assert!(!shows(&mut h, "/files/123"), "no paths on a touch device");
}
