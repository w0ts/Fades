//! The cues and sections over every big waveform: the stem lanes carry the
//! same tags and names as the one waveform, and the Track Editor has a
//! section lane and a cue lane over its waveform.

use eframe::egui::Rect;
use fades_library::CuePoint;

use super::Harness;
use super::cues::{frame_with, texts};
use super::track_editor::open_in_editor;
use super::track_sections::{load, stems_for, track_with_map};
use crate::deck_view::{BigView, WaveAbove};

/// A cue point of `kind` named `name` at `start_s`, not on a pad.
fn cue(kind: i32, name: &str, start_s: f64) -> CuePoint {
    CuePoint {
        kind,
        name: name.into(),
        start_s,
        len_s: 0.0,
        hotcue: None,
        display_order: 0,
        repeats: -1,
        color: None,
    }
}

/// Where a frame paints `text`.
pub(super) fn painted(h: &mut Harness, text: &str) -> Vec<Rect> {
    texts(&frame_with(h, Vec::new()))
        .into_iter()
        .filter(|(t, _)| t == text)
        .map(|(_, rect)| rect)
        .collect()
}

#[test]
fn the_stem_lanes_carry_the_cues_and_sections() {
    let mut h = Harness::new("section-lanes-stems");
    h.big_view_in_decks();
    let id = track_with_map(&mut h);
    stems_for(&mut h, id);
    load(&mut h, id);
    let deck = &mut h.app.decks[0];
    deck.set_parts(deck.parts().with_big_view(BigView::StemLanes));
    let list = deck.cues_mut().expect("the track's cues");
    list.add(cue(CuePoint::SECTION, "Verse", 0.5));
    list.add(cue(CuePoint::CUE, "Vox", 1.0));
    h.until("the lanes show the stems", |app| {
        app.decks[0].lanes_ready() && !app.decks[0].lanes_drawn.is_empty()
    });
    let lanes = h.app.decks[0]
        .lanes_drawn
        .iter()
        .map(|(rect, _)| *rect)
        .reduce(Rect::union)
        .expect("lanes drawn");
    for name in ["Verse", "Vox"] {
        let at = painted(&mut h, name);
        assert!(
            at.iter().any(|r| lanes.intersects(*r)),
            "{name} over the lanes {lanes:?}: {at:?}"
        );
    }
}

/// A stem's volume control is its meter too, in every view of the deck, in
/// the strip above the decks and in the mixer.
#[test]
fn the_stem_volumes_are_meters_in_every_view() {
    use fades_engine::{Command, DeckCommand};
    let mut h = Harness::new("stem-meters");
    let id = track_with_map(&mut h);
    stems_for(&mut h, id);
    load(&mut h, id);
    let view = |h: &mut Harness, view| {
        let deck = &mut h.app.decks[0];
        deck.set_parts(deck.parts().with_big_view(view));
        h.frame();
    };
    view(&mut h, BigView::Waveform);
    h.until("the stems are there", |app| app.decks[0].lanes_ready());
    let meter = |app: &crate::App| app.decks[0].stem_meter(0);
    assert!(meter(&h.app) < 1e-6, "stopped: nothing lit");
    h.app.outbox.push(Command::Deck(0, DeckCommand::TogglePlay));
    h.app.flush();
    // The stems are tones at a quarter of full scale.
    let lit = |app: &crate::App| {
        [meter(app), app.mixer.stem_meters[0][0]]
            .iter()
            .all(|m| (0.5..0.9).contains(m))
    };
    h.until("the meters are lit", lit);
    for place in [WaveAbove::Off, WaveAbove::Big] {
        let deck = &mut h.app.decks[0];
        deck.set_parts(deck.parts().with_position(place));
        view(&mut h, BigView::StemLanes);
        h.app.decks[0].stem_peaks = [0.0; fades_engine::STEMS];
        h.until("the meters are lit over the lanes", lit);
    }
}

/// Decks A and B with the same track at 6 s, its whole waveform in the big
/// strip above the decks, interleaved or not, and a hotcue at 6.5 s.
fn two_strips(name: &str, interleaved: bool) -> Harness {
    let mut h = Harness::new(name);
    h.textures = Some(crate::test_pictures::Textures::default());
    let id = track_with_map(&mut h);
    for deck in 0..2 {
        h.app.load_from_library(deck, id);
    }
    h.until_engine("both decks have the track and its grid", |s| {
        s.decks[..2].iter().all(|d| d.loaded && d.grid.is_some())
    });
    for deck in 0..2 {
        let view = &mut h.app.decks[deck];
        let parts = view
            .parts()
            .with_big_view(BigView::Waveform)
            .with_position(WaveAbove::Big)
            .with_paired_lanes(interleaved);
        view.set_parts(parts);
        let list = view.cues_mut().expect("the track's cues");
        list.add(CuePoint {
            hotcue: Some(1),
            ..cue(CuePoint::CUE, "Vox", 6.5)
        });
        let hotcues = list.hotcues();
        h.app.send_hotcues(deck, hotcues);
        let seek = fades_engine::DeckCommand::Seek { seconds: 6.0 };
        h.app.outbox.push(fades_engine::Command::Deck(deck, seek));
    }
    h.app.flush();
    h.until_engine("both decks at 6 s", |s| {
        s.decks[..2]
            .iter()
            .all(|d| (d.position_s - 6.0).abs() < 0.1)
    });
    h.until("both decks show the map", |app| {
        app.decks[..2].iter().all(|d| d.section_starts().len() == 3)
    });
    h.frame();
    h
}

/// Interleaved, the two decks' cue tags meet on the line between the waves
/// and the sections keep to the strip's outer edges. A section whose start
/// has gone by keeps its name at the left.
#[test]
fn interleaved_decks_have_their_cues_together_and_their_sections_outside() {
    let mut h = two_strips("section-interleaved", true);
    let strip = h.app.decks[0].strip_rect().expect("a strip");
    let line = strip.center().y;
    let inside = |h: &mut Harness, text: &str| {
        let mut at = painted(h, text);
        at.retain(|r| strip.contains(r.center()));
        at.sort_by(|a, b| a.top().total_cmp(&b.top()));
        assert_eq!(at.len(), 2, "{text} on each deck: {at:?}");
        at
    };
    let cues = inside(&mut h, "Vox");
    assert!(cues[0].bottom() <= line + 1.0 && cues[1].top() >= line - 1.0);
    assert!(cues[1].bottom() - cues[0].top() < 30.0, "{cues:?}");
    for name in ["Intro", "Build"] {
        let at = inside(&mut h, name);
        assert!(
            at[0].top() - strip.top() < 5.0,
            "{name}: {at:?} in {strip:?}"
        );
        assert!(strip.bottom() - at[1].bottom() < 5.0, "{name}: {at:?}");
    }
    // The bar numbers mirror each other too, next to the sections.
    let bars = inside(&mut h, "3");
    let gaps = (
        bars[0].top() - strip.top(),
        strip.bottom() - bars[1].bottom(),
    );
    assert!((gaps.0 - gaps.1).abs() < 3.0, "{bars:?} in {strip:?}");
    assert!(gaps.0 < strip.height() / 4.0, "{bars:?} in {strip:?}");
    let intro = inside(&mut h, "Intro")[0];
    assert!(
        (0.0..20.0).contains(&(intro.left() - strip.left())),
        "{intro:?} at the left of {strip:?}"
    );
}

#[test]
#[ignore = "writes pictures; set FADES_SECTION_SHOTS=<dir>"]
fn pictures_of_the_strips() {
    let dir = std::path::PathBuf::from(
        fades_formats::env::var_os("FADES_SECTION_SHOTS").expect("FADES_SECTION_SHOTS=<dir>"),
    );
    std::fs::create_dir_all(&dir).unwrap();
    for (name, interleaved) in [("interleaved", true), ("separate", false)] {
        let mut h = two_strips(&format!("section-strips-{name}"), interleaved);
        h.ctx.set_pixels_per_point(2.0);
        for _ in 0..10 {
            h.frame();
        }
        let strips = [0, 1].map(|d| h.app.decks[d].strip_rect().expect("a strip"));
        let whole = picture(&mut h);
        cut(&whole, strips[0].union(strips[1]), 2.0)
            .save(dir.join(format!("strips-{name}.png")))
            .unwrap();
    }
}

#[test]
fn the_track_editor_has_a_section_lane_and_a_cue_lane() {
    let mut h = Harness::new("section-lanes-editor");
    let id = track_with_map(&mut h);
    open_in_editor(&mut h, id);
    h.app
        .editor
        .view
        .cues_mut()
        .expect("the track's cues")
        .add(cue(CuePoint::CUE, "Vox", 1.0));
    h.until("the editor has the track's map", |app| {
        app.editor.view.section_starts().len() == 3
    });
    assert_eq!(h.app.decks[0].track_id(), None, "only the editor has it");
    for name in ["Intro", "Vox"] {
        assert!(!painted(&mut h, name).is_empty(), "{name} in the editor");
    }
}

/// The whole window as drawn by the next frame, at the context's pixels
/// per point: the textures kept since the harness began.
pub(super) fn picture(h: &mut Harness) -> image::RgbaImage {
    let shapes = frame_with(h, Vec::new());
    let ppp = h.ctx.pixels_per_point();
    let prims = h.ctx.tessellate(shapes, ppp);
    let size = ((h.screen.x * ppp) as usize, (h.screen.y * ppp) as usize);
    let mut px = vec![[0.0f32; 4]; size.0 * size.1];
    let textures = h.textures.as_ref().expect("textures kept");
    crate::test_pictures::fill(&mut px, size, &prims, (ppp, textures));
    crate::test_pictures::image(&px, size)
}

/// `whole` cut to `rect` (points) at `ppp` pixels per point.
pub(super) fn cut(whole: &image::RgbaImage, rect: Rect, ppp: f32) -> image::RgbaImage {
    let at = |v: f32| (v * ppp).max(0.0) as u32;
    let (x, y) = (at(rect.left()), at(rect.top()));
    let w = at(rect.width()).min(whole.width() - x);
    let h = at(rect.height()).min(whole.height() - y);
    image::imageops::crop_imm(whole, x, y, w, h).to_image()
}

#[test]
#[ignore = "writes pictures; set FADES_SECTION_SHOTS=<dir>"]
fn pictures_of_the_lanes() {
    let dir = std::path::PathBuf::from(
        fades_formats::env::var_os("FADES_SECTION_SHOTS").expect("FADES_SECTION_SHOTS=<dir>"),
    );
    std::fs::create_dir_all(&dir).unwrap();
    let mut h = Harness::new("section-lanes-pictures");
    h.textures = Some(crate::test_pictures::Textures::default());
    h.ctx.set_pixels_per_point(2.0);
    let id = track_with_map(&mut h);
    stems_for(&mut h, id);
    load(&mut h, id);
    let deck = &mut h.app.decks[0];
    deck.set_parts(deck.parts().with_big_view(BigView::StemLanes));
    let list = deck.cues_mut().expect("the track's cues");
    list.add(cue(CuePoint::SECTION, "Verse", 5.0));
    list.add(CuePoint {
        hotcue: Some(1),
        ..cue(CuePoint::CUE, "Vox", 6.5)
    });
    list.add(cue(CuePoint::CUE, "Riser", 7.0));
    let hotcues = list.hotcues();
    h.app.send_hotcues(0, hotcues);
    h.app.save_cues(0);
    h.app.outbox.push(fades_engine::Command::Deck(
        0,
        fades_engine::DeckCommand::Seek { seconds: 6.0 },
    ));
    h.app.flush();
    h.until_engine("deck A at 6 s", |s| {
        (s.decks[0].position_s - 6.0).abs() < 0.1
    });
    h.until("the lanes show the stems", |app| {
        app.decks[0].lanes_ready() && !app.decks[0].lanes_drawn.is_empty()
    });
    h.tap_key(eframe::egui::Key::Escape);
    for _ in 0..10 {
        h.frame();
    }
    let whole = picture(&mut h);
    whole.save(dir.join("window-stem-lanes.png")).unwrap();
    let deck_rect = h.app.drawn_rows[0]
        .decks
        .iter()
        .find_map(|&(d, rect, _)| rect.filter(|_| d == 0))
        .expect("deck A drawn");
    cut(&whole, deck_rect, 2.0)
        .save(dir.join("deck-stem-lanes.png"))
        .unwrap();
    open_in_editor(&mut h, id);
    for _ in 0..10 {
        h.frame();
    }
    picture(&mut h)
        .save(dir.join("track-editor-lanes.png"))
        .unwrap();
}
