//! The controller's centre buttons: SNAP, the clock's MASTER and the
//! browse encoder.

use fades_control::Action;

use super::Harness;

#[test]
fn snap_from_a_controller_turns_snap_on_and_off() {
    let mut h = Harness::new("centre-snap");
    let before = h.app.settings.snap;
    h.press(Action::Snap);
    assert_eq!(h.app.settings.snap, !before);
    h.press(Action::Snap);
    assert_eq!(h.app.settings.snap, before);
}

#[test]
fn master_from_a_controller_turns_the_clock_lead_on_and_back_to_auto() {
    let mut h = Harness::new("centre-master");
    h.app.settings.auto_master = true;
    h.app.send_deck_settings();
    h.frame();
    h.until_engine("auto master is on", |state| state.sync.auto);
    h.press(Action::ClockMaster);
    h.frame();
    assert!(!h.app.settings.auto_master, "auto would hand the lead back");
    h.until_engine("the clock leads", |state| {
        !state.sync.auto && state.sync.master.is_none()
    });
    h.press(Action::ClockMaster);
    h.frame();
    assert!(h.app.settings.auto_master, "off goes back to auto");
    h.until_engine("auto master picks the lead", |state| state.sync.auto);
}

#[test]
fn a_controller_opens_and_closes_the_folder_selected_in_the_tree() {
    let mut h = Harness::new("centre-tree");
    let root = h.dir.join("Music");
    std::fs::create_dir_all(root.join("House")).unwrap();
    h.app.browser.set_folders(vec![root.clone()]);
    for _ in 0..64 {
        if h.app.browser.shown_folder() == Some(root.as_path()) {
            break;
        }
        h.press(Action::BrowserTree);
    }
    assert_eq!(h.app.browser.shown_folder(), Some(root.as_path()));
    assert!(!h.app.browser.folder_open(&root), "closed at first");
    h.press(Action::BrowserExpand);
    assert!(h.app.browser.folder_open(&root));
    h.press(Action::BrowserTree);
    assert_eq!(
        h.app.browser.shown_folder(),
        Some(root.join("House").as_path()),
        "the tree reaches its subfolder"
    );
    let state = h.app.engine_state();
    h.app.execute(
        Action::BrowserTree,
        fades_control::Trigger::Delta(-1.0),
        &state,
    );
    assert_eq!(h.app.browser.shown_folder(), Some(root.as_path()));
    h.press(Action::BrowserExpand);
    assert!(!h.app.browser.folder_open(&root), "and closed again");
}
