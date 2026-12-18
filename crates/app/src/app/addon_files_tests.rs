//! The add-ons' files through the app, with an opener that gives a stand-in.

use std::path::Path;

use super::*;
use crate::addon::{Addon, Host, Services, present, unregister_all};

const BUILD: &str = "0.5.0 new 1.100.1";

fn mark(name: &str, version: &str, build: &str) -> [u8; mark::LEN] {
    mark::mark(name, version, build, [""; 3])
}

#[derive(Default)]
struct StandIn;

impl Addon for StandIn {
    fn name(&self) -> String {
        "Stand-in".into()
    }

    fn start(&mut self, _: Services, host: &mut dyn Host) {
        host.notify("started");
    }
}

fn opener() -> Opener {
    Opener {
        build: BUILD,
        open: |_: &Path| Ok(Box::new(StandIn)),
    }
}

/// An app that opens the add-ons in `folder`.
fn app_in(folder: &Path) -> App {
    unregister_all();
    let (mut app, _renderer) = App::offline();
    app.open_addon_files_in(opener(), folder.to_owned());
    app
}

#[test]
fn an_addon_opens_after_a_yes_and_at_every_later_start() {
    let dir = tempfile::tempdir().unwrap();
    files::put(dir.path(), "a.dylib", &mark("Stand-in", "1.0.0", BUILD)).unwrap();
    let mut app = app_in(dir.path());
    assert!(!present(), "asked first");
    let file = app.addon_files.asking.pop_front().unwrap();
    app.answer_addon_file(&file, true);
    assert!(present(), "opened at once");
    let answers = app.settings.addon_answers.clone();

    unregister_all();
    let (mut again, _renderer) = App::offline();
    again.settings.addon_answers = answers;
    again.addon_file_prompts(&Context::default());
    again.open_addon_files_in(opener(), dir.path().to_owned());
    // The first start drew no frame with it: that counts as having ended the app.
    assert!(!present());
    assert_eq!(again.addon_files.asking.len(), 1);
    again.addon_files = AddonFiles::default();
    again.open_addon_files_in(opener(), dir.path().to_owned());
    assert!(present());
    assert!(again.addon_files.asking.is_empty());
    unregister_all();
}

#[test]
fn the_question_waits_for_the_setup() {
    let dir = tempfile::tempdir().unwrap();
    files::put(dir.path(), "a.dylib", &mark("Stand-in", "1.0.0", BUILD)).unwrap();
    let mut app = app_in(dir.path());
    app.change_music_folder();
    assert!(app.full_page());
    let ctx = Context::default();
    app.addon_file_prompts(&ctx);
    assert!(app.addon_files.ask.is_none());
    assert_eq!(app.addon_files.asking.len(), 1, "still to be asked");
}

#[test]
fn a_file_changed_after_the_question_does_not_open() {
    let dir = tempfile::tempdir().unwrap();
    let path = files::put(dir.path(), "a.dylib", &mark("Stand-in", "1.0.0", BUILD)).unwrap();
    let mut app = app_in(dir.path());
    let file = app.addon_files.asking.pop_front().unwrap();
    std::fs::write(&path, mark("Stand-in", "1.0.1", BUILD)).unwrap();
    app.answer_addon_file(&file, true);
    assert!(!present());
    unregister_all();
}

#[test]
fn a_no_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    files::put(dir.path(), "a.dylib", &mark("Stand-in", "1.0.0", BUILD)).unwrap();
    let mut app = app_in(dir.path());
    let file = app.addon_files.asking.pop_front().unwrap();
    app.answer_addon_file(&file, false);
    app.open_addon_files_in(opener(), dir.path().to_owned());
    assert!(!present());
    assert!(app.addon_files.asking.is_empty(), "not asked again");
    // Switched on in Preferences: the same question, and nothing opens before its answer.
    app.addon_switched_on(0);
    assert_eq!(app.addon_files.asking.len(), 1);
    assert!(!present());
    assert!(!app.settings.addon_answers[0].open);
}

#[test]
fn the_file_for_another_build_stays_shut_until_the_right_one_opens() {
    let dir = tempfile::tempdir().unwrap();
    let old = files::put(dir.path(), "a.dylib", &mark("Stand-in", "0.9.0", "older")).unwrap();
    let mut app = app_in(dir.path());
    assert!(app.addon_files.asking.is_empty());
    assert!(old.exists(), "kept: the earlier app may still need it");
    let listed = app.prefs.addon_files.clone().unwrap();
    assert!(!listed[0].fits);

    let source = tempfile::tempdir().unwrap();
    let new = source.path().join("b.dylib");
    std::fs::write(&new, mark("Stand-in", "1.0.0", BUILD)).unwrap();
    app.add_addon_file(&new);
    let file = app.addon_files.asking.pop_front().unwrap();
    assert_eq!(file.path, dir.path().join("b.dylib"));
    app.answer_addon_file(&file, true);
    assert!(present());
    assert!(old.exists(), "for going back to the earlier app");
    assert!(app.prefs.addon_files.clone().unwrap()[0].fits);
    unregister_all();
}

#[test]
fn a_newer_file_of_an_open_addon_takes_its_place_at_the_next_start() {
    let dir = tempfile::tempdir().unwrap();
    let first = files::put(dir.path(), "a.dylib", &mark("Stand-in", "1.0.0", BUILD)).unwrap();
    let mut app = app_in(dir.path());
    let file = app.addon_files.asking.pop_front().unwrap();
    app.answer_addon_file(&file, true);
    let second = files::put(dir.path(), "b.dylib", &mark("Stand-in", "1.0.1", BUILD)).unwrap();
    let file = files::look(&second).unwrap().unwrap();
    app.addon_files.files.push(file.clone());
    app.answer_addon_file(&file, true);
    assert_eq!(app.addon_files.open, ["Stand-in"], "not opened twice");
    assert!(!first.exists());
    assert!(second.exists());
    unregister_all();
}

#[test]
fn a_file_that_is_no_addon_is_not_added() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_in(dir.path());
    let source = tempfile::tempdir().unwrap();
    let other = source.path().join("c.dylib");
    std::fs::write(&other, b"something else").unwrap();
    app.add_addon_file(&other);
    assert!(app.addon_files.asking.is_empty());
    assert!(!dir.path().join("c.dylib").exists());
}

#[test]
fn the_file_an_update_brings_opens_at_the_next_start_without_a_question() {
    let dir = tempfile::tempdir().unwrap();
    let old = files::put(dir.path(), "a.dylib", &mark("Stand-in", "0.9.0", "older")).unwrap();
    let mut app = app_in(dir.path());
    let update = tempfile::tempdir().unwrap();
    let new = update.path().join("b.dylib");
    std::fs::write(&new, mark("Stand-in", "1.0.0", BUILD)).unwrap();
    app.keep_updated_addon(&new).unwrap();
    assert!(old.exists(), "the copy running now still opens it");
    // The new version starts.
    app.open_addon_files_in(opener(), dir.path().to_owned());
    assert!(present());
    assert!(app.addon_files.asking.is_empty());
    unregister_all();
}

#[test]
fn the_file_fetched_for_this_build_opens_at_once_and_one_that_does_not_fit_is_not_kept() {
    let dir = tempfile::tempdir().unwrap();
    let old = files::put(dir.path(), "a.dylib", &mark("Stand-in", "0.9.0", "older")).unwrap();
    let mut app = app_in(dir.path());
    let old_file = files::look(&old).unwrap().unwrap();
    let name = || "b.dylib".to_owned();
    for wrong in [
        mark("Stand-in", "1.0.0", "another"),
        mark("Other", "1.0.0", BUILD),
    ] {
        app.use_fetched_addon(&old_file, Ok(Some((name(), wrong.to_vec()))));
        assert!(!dir.path().join("b.dylib").exists());
    }
    app.use_fetched_addon(&old_file, Ok(None));
    app.use_fetched_addon(&old_file, Err("offline".into()));
    assert!(!present());

    let (tx, rx) = mpsc::channel();
    app.addon_files.fetching.push((old_file, rx));
    app.take_fetched_addons(&Context::default());
    assert_eq!(app.addon_files.fetching.len(), 1, "still on its way");
    let right = mark("Stand-in", "1.0.0", BUILD).to_vec();
    tx.send(Ok(Some((name(), right)))).unwrap();
    app.take_fetched_addons(&Context::default());
    assert!(present(), "without a restart");
    assert!(app.prefs.addon_files.clone().unwrap()[0].fits);
    assert!(app.settings.addon_answers[0].open, "and at the next start");
    unregister_all();
}

#[test]
fn the_plain_app_opens_no_files() {
    unregister_all();
    let (app, _renderer) = App::offline();
    assert!(app.addon_files.source.is_none());
    assert!(app.prefs.addon_files.is_none(), "nor lists them");
}
