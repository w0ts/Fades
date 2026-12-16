//! Fades' own trash through the whole app, on an iPad and an iPhone: Empty
//! Trash in Preferences, a recorded set that goes and comes back, and the
//! pictures of the page, the setting and the questions.

use eframe::egui;

use super::super::Harness;
use super::super::layout::themed;
use super::super::section_lanes::picture;
use super::{button, click, frame_with_texts, phone, settle, tablet, tap};
use crate::prefs::Section;
use crate::trash::{KeepFor, Own, Trash};

fn own(h: &Harness) -> Own {
    Own::new(h.dir.join(".trash"))
}

/// Deletes new tracks `names` into Fades' own trash.
fn with_deleted(h: &mut Harness, names: &[&str]) {
    let trash = own(h);
    h.app.browser.set_trash(Trash::Own(trash));
    let ids = h.tracks(names);
    h.app.browser.delete_from_disk(&ids);
    h.app.browser.wait_for_deletion();
    h.app.browser.wait_for_trash();
    assert_eq!(own(h).list().items.len(), names.len());
}

/// Preferences at the files' settings, scrolled there.
fn open_setting(h: &mut Harness) {
    let ctx = h.ctx.clone();
    h.app.prefs.open_section(&ctx, Section::FileManagement);
    crate::prefs::search::Search::target_in(&ctx, "Trash".to_owned());
    still(h);
}

/// Frames until what opens or scrolls has come to rest.
fn still(h: &mut Harness) {
    for _ in 0..60 {
        h.ui_frame();
    }
}

fn shows(h: &mut Harness, start: &str) -> bool {
    frame_with_texts(h)
        .iter()
        .any(|(t, _)| t.starts_with(start))
}

#[test]
fn empty_trash_in_preferences_asks_then_empties_whatever_the_setting() {
    for mut h in [tablet("trash-prefs-tablet"), phone("trash-prefs-phone")] {
        with_deleted(&mut h, &["A", "B"]);
        h.app.browser.keep_deleted_for(KeepFor::Never);
        h.app.browser.wait_for_trash();
        open_setting(&mut h);
        settle(&mut h);
        assert!(shows(&mut h, "2 files · "));
        tap(&mut h, "Empty Trash");
        settle(&mut h);
        assert!(shows(&mut h, "Delete all 2 files in the Trash ("));
        assert_eq!(own(&h).list().items.len(), 2, "not before the answer");
        h.app.browser.answer_trash_yes();
        h.app.browser.wait_for_trash();
        assert_eq!(own(&h).list().items.len(), 0);
        settle(&mut h);
        assert!(shows(&mut h, "The Trash is empty"));
        tap(&mut h, "Empty Trash");
        assert!(!h.app.browser.trash_asks(), "nothing to empty: no question");
    }
}

#[test]
fn computers_have_no_trash_setting() {
    let mut h = tablet("trash-prefs-none");
    open_setting(&mut h);
    settle(&mut h);
    assert!(!shows(&mut h, "Empty Trash"));
    assert!(!shows(&mut h, "Keep deleted files for"));
}

#[test]
fn a_deleted_set_goes_to_the_trash_and_comes_back_to_the_list() {
    let mut h = tablet("trash-set");
    let trash = own(&h);
    h.app.browser.set_trash(Trash::Own(trash));
    let dir = h.app.sets_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let set = dir.join("Friday.fset");
    std::fs::write(&set, b"a set").unwrap();
    h.app.browser.trash_file(set.clone());
    h.until("the set is in the trash", |_| !set.exists());
    h.app.browser.wait_for_deletion();
    h.app.browser.wait_for_trash();
    let items = own(&h).list().items;
    assert_eq!(items[0].name, "Friday.fset");
    h.app.browser.put_back(vec![items[0].id.clone()]);
    h.app.browser.wait_for_trash();
    assert!(set.is_file());
    assert!(h.app.browser.take_files_moved(), "the list is read again");
}

/// Deleting a sound of a kit, then the kit, through their buttons, and back.
#[test]
fn a_kit_and_its_sound_go_to_the_trash_and_come_back() {
    let mut h = tablet("trash-kits");
    let trash = own(&h);
    h.app.browser.set_trash(Trash::Own(trash));
    let dir = h.dir.join("Kits");
    let mut kits = crate::kits::KitLibrary::open(dir.clone());
    let id = kits.create("House").unwrap();
    let hit = fades_decode::Track::from_stereo(44_100, vec![0.1; 800]);
    let file = crate::sample_capture::write_wav(&h.dir.join("in"), "kick", &hit).unwrap();
    kits.add_sound(&id, &file).unwrap();
    h.app.fx.kits = kits;
    let sounds = |app: &crate::App| app.fx.kits.find("house").map(|k| k.kit.sounds.len());
    let tracks = |h: &mut Harness| h.app.browser.library().unwrap().tracks().unwrap().len();
    let before = tracks(&mut h);

    let ctx = h.ctx.clone();
    h.app.prefs.open_section(&ctx, Section::DrumMachine);
    still(&mut h);
    tap(&mut h, "×");
    h.until("the sound is gone", |h| sounds(h) == Some(0));
    h.app.browser.wait_for_trash();
    assert!(!dir.join("house/kick.wav").exists());
    let sound = own(&h).list().items[0].clone();
    assert_eq!(sound.name, "kick (House)");

    tap(&mut h, "Delete");
    settle(&mut h);
    assert!(shows(&mut h, "Move the kit “House”"));
    assert!(dir.join("house").exists(), "not before the answer");
    let buttons: Vec<egui::Pos2> = frame_with_texts(&mut h)
        .into_iter()
        .filter(|(t, _)| t == "Delete")
        .map(|(_, rect)| rect.center())
        .collect();
    assert_eq!(buttons.len(), 2, "the kit's and the question's");
    click(&mut h, buttons[1], egui::PointerButton::Primary);
    h.until("the kit is gone", |h| sounds(h).is_none());
    h.app.browser.wait_for_trash();
    assert!(!dir.join("house").exists());

    for item in own(&h).list().items {
        h.app.browser.put_back(vec![item.id]);
        h.app.browser.wait_for_trash();
        h.ui_frame();
    }
    assert_eq!(sounds(&h.app), Some(1), "the kit, then its sound");
    assert!(dir.join("house/kick.wav").is_file());
    assert_eq!(own(&h).list().items, []);
    assert_eq!(tracks(&mut h), before, "no track of a sound");
}

#[test]
#[ignore = "writes pictures; set FADES_TRASH_SHOTS=<dir>"]
fn pictures_of_the_trash() {
    let dir = std::path::PathBuf::from(
        fades_formats::env::var_os("FADES_TRASH_SHOTS").expect("FADES_TRASH_SHOTS=<dir>"),
    );
    std::fs::create_dir_all(&dir).unwrap();
    let names = [
        "Ann - Morning",
        "Bob - A rather long name (Extended Mix)",
        "Take 4",
    ];
    for name in ["ipad", "iphone", "desktop"] {
        let mut h = match name {
            "ipad" => tablet("trash-shot-ipad"),
            "iphone" => phone("trash-shot-iphone"),
            _ => themed("trash-shot-desktop"),
        };
        // Textures are handed over once: a fresh context, as if just opened.
        h.ctx = egui::Context::default();
        h.textures = Some(crate::test_pictures::Textures::default());
        h.ctx.set_pixels_per_point(2.0);
        crate::theme::apply_for(&h.ctx, name != "desktop");
        let save = |h: &mut Harness, what: &str| {
            still(h);
            picture(h)
                .save(dir.join(format!("{name}-{what}.png")))
                .unwrap();
        };
        if name == "desktop" {
            let ids = h.tracks(&names);
            h.app.browser.ask_delete(&ids);
            save(&mut h, "delete");
            h.app.browser.ask_delete(&[]);
            // The default trash refuses, as a drive without one does.
            h.app.browser.delete_from_disk(&ids);
            h.app.browser.wait_for_deletion();
            save(&mut h, "refused");
            continue;
        }
        crate::app::hub::draw_as_touch_screen(&h.ctx);
        settle(&mut h);
        with_deleted(&mut h, &names);
        settle(&mut h);
        tap(&mut h, "Library");
        settle(&mut h);
        save(&mut h, "pane");
        h.app.browser.open_trash_page();
        save(&mut h, "page");
        h.app.browser.ask_empty_trash();
        save(&mut h, "question");
        h.app.browser.drop_trash_question();
        open_setting(&mut h);
        save(&mut h, "setting");
        let _ = button(&mut h, "Empty Trash");
    }
}
