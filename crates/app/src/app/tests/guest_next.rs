//! A guest drive in Next through the whole app: "Analyse" writes its
//! analysis file on the drive (a folder inside the test's own temporary
//! folder), then its tracks are suggested and load from Next as from the
//! guest list, never joining the library.

use super::{Harness, silent_wav};
use crate::drive_watch::Mounts;
use crate::guests::next_pool::next_index;

#[test]
fn an_analysed_guest_drive_is_suggested_by_next_and_loads_from_it() {
    let mut h = Harness::new("guest-next");
    let base = h.dir.join("Drives");
    let root = base.join("KEY");
    std::fs::create_dir_all(&root).unwrap();
    h.app.browser.set_mounts(Mounts::under(&base));
    silent_wav(&root, "Guest - Opener");
    h.look_at_drives();
    h.until("the guest is read", |app| app.browser.guests_read());
    h.frame();
    let (id, name, count) = h.app.browser.guest_list()[0].clone();
    assert_eq!((name.as_str(), count), ("KEY", 1));
    h.app.switch_guest_collection("KEY", true);

    h.app.browser.open_matching();
    h.app.browser.update_matches();
    let shown = h.app.browser.search_shown("");
    assert!(
        shown.iter().all(|r| next_index(*r).is_none()),
        "no file yet"
    );
    assert_eq!(
        h.app.browser.next_notes(),
        ["This drive has no Fades analysis: right-click it and choose Analyse."]
    );

    h.app.browser.analyse_guest_now(id).unwrap();
    let file = fades_library::drive_analysis::file(&root);
    assert!(file.is_file(), "written on the drive");
    let on_drive = fades_library::drive_analysis::read_trusted(&root)
        .unwrap()
        .unwrap();
    assert_eq!(on_drive.entries.len(), 1);
    assert_eq!(on_drive.entries[0].path, "Guest - Opener.wav");

    h.app.browser.update_matches();
    let shown = h.app.browser.search_shown("");
    assert_eq!(shown.len(), 1);
    let row = shown[0];
    assert!(next_index(row).is_some());
    assert_eq!(h.app.browser.next_notes(), Vec::<&str>::new());
    assert_eq!(h.app.browser.resolve(row), None, "never imported");

    h.app.load_match(0, row, crate::stems::LoadAs::Primary);
    h.until("deck A plays the guest's track", |app| {
        app.decks[0].guest().is_some() && !app.decks[0].is_busy()
    });
    assert_eq!(
        h.app.decks[0].guest().map(|g| g.play.title.as_str()),
        Some("Opener")
    );
    assert_eq!(h.app.decks[0].track_id(), None);
    assert!(
        h.app
            .browser
            .library()
            .unwrap()
            .tracks()
            .unwrap()
            .is_empty(),
        "no library row"
    );
}
