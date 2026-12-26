//! The two decks of a pair interleaved on an iPad and an iPhone: one strip
//! for both, on the main screen (where the waves meet) and over a deck on
//! its own screen.

use std::path::PathBuf;

use eframe::egui::Rect;

use super::column_buttons::{ipad, window};
use super::{Harness, Slide, phone, settle, tablet};
use crate::deck_view::BigWave;

/// `h` with `decks` decks on the main screen, interleaved or not.
fn main(mut h: Harness, decks: usize, interleaved: bool) -> Harness {
    h.app.settings.deck_count = decks;
    h.app.settings.hub_main = true;
    h.app.settings.main_four = decks == 4;
    if (h.app.decks[0].parts().big_wave == BigWave::Interleaved) != interleaved {
        h.app.toggle_interleaved();
    }
    settle(&mut h);
    settle(&mut h);
    h
}

fn strip(h: &Harness, deck: usize) -> Rect {
    h.app.decks[deck].strip_rect().expect("its strip is drawn")
}

fn card(h: &Harness, deck: usize) -> Rect {
    h.app.decks[deck].card_rect().expect("its card is drawn")
}

#[test]
fn two_decks_share_one_strip_between_them_on_the_main_screen() {
    for (name, make) in [
        ("inter-ipad", tablet as fn(&str) -> Harness),
        ("inter-phone", phone),
    ] {
        let apart = main(make(&format!("{name}-off")), 2, false);
        assert_ne!(strip(&apart, 0), strip(&apart, 1), "{name}: each its own");
        let h = main(make(name), 2, true);
        let both = strip(&h, 0);
        assert_eq!(both, strip(&h, 1), "{name}: one strip");
        assert!(card(&h, 0).bottom() <= both.top() + 1.5, "{name}: under A");
        assert!(both.bottom() <= card(&h, 1).top() + 1.5, "{name}: over B");
        let alone = strip(&apart, 0).height() + strip(&apart, 1).height();
        assert!(
            (both.height() - alone).abs() < 8.0,
            "{name}: as tall as the two: {} and {alone}",
            both.height()
        );
        assert!(
            card(&h, 1).bottom() <= h.screen.y + 1.0,
            "{name}: the last deck stays on the screen"
        );
    }
}

#[test]
fn four_decks_show_two_strips_in_the_middle_of_the_main_screen() {
    let h = main(tablet("inter-four"), 4, true);
    let (ab, cd) = (strip(&h, 0), strip(&h, 2));
    assert_eq!(ab, strip(&h, 1));
    assert_eq!(cd, strip(&h, 3));
    assert!(ab.bottom() <= cd.top() + 1.5, "{ab:?} over {cd:?}");
    // C and A over them, B and D under them.
    for d in [2, 0] {
        assert!(card(&h, d).bottom() <= ab.top() + 1.5, "deck {d}");
    }
    for d in [1, 3] {
        assert!(cd.bottom() <= card(&h, d).top() + 1.5, "deck {d}");
    }
    assert!(card(&h, 3).bottom() <= h.screen.y + 1.0);
}

#[test]
fn a_deck_screen_of_an_ipad_interleaves_and_a_phones_keeps_its_one_wave() {
    let mut h = main(tablet("inter-deck"), 4, true);
    h.app.hub_slide = Some(Slide::Deck(1));
    settle(&mut h);
    assert_eq!(strip(&h, 0), strip(&h, 1));
    assert_eq!(strip(&h, 2), strip(&h, 3));
    assert!(card(&h, 1).bottom() <= h.screen.y + 1.0);
    let mut h = main(phone("inter-deck-phone"), 2, true);
    let both = strip(&h, 1);
    h.app.hub_slide = Some(Slide::Deck(1));
    settle(&mut h);
    let own = strip(&h, 1);
    assert!(
        own.bottom() <= card(&h, 1).top() + 1.5,
        "{own:?}, was {both:?}"
    );
}

#[test]
#[ignore = "writes pictures; set FADES_HUB_SHOTS=<dir>"]
fn pictures_of_interleaved_decks() {
    let dir = PathBuf::from(
        fades_formats::env::var_os("FADES_HUB_SHOTS").expect("FADES_HUB_SHOTS=<dir>"),
    );
    std::fs::create_dir_all(&dir).unwrap();
    for (name, make, pixels) in [
        ("interleaved-ipad", ipad as fn(&str) -> Harness, 1.5),
        ("interleaved-iphone", phone, 2.0),
    ] {
        let mut h = make(name);
        h.textures = Some(crate::test_pictures::Textures::default());
        super::super::stand_in_stems(&mut h);
        let own = h.dir.join("Stems");
        let place = fades_library::storage::own_stem_file;
        let (id, stems) = super::super::track_with_stem_place(&mut h, "both", 100, place, &own);
        crate::stems::write_stale(&stems, 10 * crate::app::tests::RATE as usize);
        h.frame();
        for deck in [0, 1] {
            h.app.load_from_library(deck, id);
            h.until("the deck shows its lanes", |app| {
                app.decks[deck].lanes_ready()
            });
        }
        let mut h = main(h, 2, true);
        let shoot = |h: &mut Harness, look: &str| {
            window(h, pixels, 8)
                .save(dir.join(format!("{name}-{look}.png")))
                .unwrap();
        };
        shoot(&mut h, "together");
        h.app.toggle_interleaved();
        shoot(&mut h, "apart");
    }
}
