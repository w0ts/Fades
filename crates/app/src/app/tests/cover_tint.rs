//! The decks and their mixer strips tinted with the colour of the cover
//! (`Settings::deck_tint_cover`).

use std::path::PathBuf;

use eframe::egui::Color32;

use super::Harness;
use super::layout::themed;
use super::section_lanes::picture;
use crate::theme::{self, COVER_WASH, DECK_WASH};

const COVER: Color32 = Color32::from_rgb(230, 120, 40);

fn washes(h: &mut Harness) -> [Color32; 4] {
    h.frame();
    let t = theme::get(&h.ctx);
    std::array::from_fn(|d| t.deck_wash(d))
}

#[test]
fn the_cover_tints_its_deck_only_while_both_options_are_on() {
    let mut h = themed("cover-tint");
    let ids = h.tracks(&["With", "Without"]);
    for (deck, id) in ids.iter().enumerate() {
        h.app.load_from_library(deck, *id);
    }
    h.until("both loaded", |app| {
        app.decks[..2].iter().all(|d| d.track_id().is_some())
    });
    h.app.decks[0].give_cover_colour(COVER);
    let own = |d: usize| theme::DECKS[d].gamma_multiply(DECK_WASH);
    assert_eq!(washes(&mut h)[0], own(0), "off at first");
    h.app.settings.deck_tint_cover = true;
    let tinted = washes(&mut h);
    assert_eq!(tinted[0], COVER.gamma_multiply(COVER_WASH));
    assert_eq!(tinted[1], own(1), "no cover: the deck's own colour");
    h.app.settings.deck_tint = false;
    assert_eq!(washes(&mut h)[0], own(0), "no tint at all");
}

/// The mp3 files of `FADES_COVER_TRACKS`, two at a time on decks A and B.
#[test]
#[ignore = "writes pictures; set FADES_COVER_TRACKS=<dir> and FADES_COVER_SHOTS=<dir>"]
fn pictures_of_the_cover_tint() {
    let dir = |name: &str| PathBuf::from(fades_formats::env::var_os(name).expect(name));
    let (from, to) = (dir("FADES_COVER_TRACKS"), dir("FADES_COVER_SHOTS"));
    std::fs::create_dir_all(&to).unwrap();
    let mut files: Vec<PathBuf> = std::fs::read_dir(from)
        .unwrap()
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "mp3"))
        .collect();
    files.sort();
    for (n, pair) in files.chunks(2).enumerate() {
        let mut h = themed(&format!("cover-shots-{n}"));
        h.screen = eframe::egui::vec2(1500.0, 620.0);
        h.textures = Some(crate::test_pictures::Textures::default());
        h.app.settings.deck_tint_cover = true;
        let ids = h.app.browser.add_files(pair);
        for (deck, id) in ids.iter().enumerate() {
            h.app.load_from_library(deck, *id);
        }
        let last = ids.len();
        h.until("the covers are read", |app| {
            app.decks[..last].iter().all(|d| d.cover_colour().is_some())
        });
        for _ in 0..200 {
            h.frame();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        super::hub::tap(&mut h, "Cancel");
        for _ in 0..30 {
            h.frame();
        }
        picture(&mut h).save(to.join(format!("{n}.png"))).unwrap();
    }
}
