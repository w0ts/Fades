//! The bars to the next cue in the deck's header: red from the warning the
//! preferences pick, in the readout's own colour with the warning off;
//! the setting as a settings file carries it.

use eframe::egui::{Color32, Shape, epaint::ClippedShape};

use super::Harness;
use super::cues::frame_with;
use super::track_sections::{load, track_with_map};
use crate::prefs::Settings;

/// The colour of every painted text with the bars to the next cue.
fn bar_readouts(shapes: &[ClippedShape]) -> Vec<Color32> {
    fn walk(shape: &Shape, out: &mut Vec<Color32>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            Shape::Text(t) if t.galley.text().contains(" bars (") => {
                let ink = t
                    .galley
                    .job
                    .sections
                    .first()
                    .map_or(t.fallback_color, |s| s.format.color);
                out.push(ink);
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for s in shapes {
        walk(&s.shape, &mut out);
    }
    out
}

#[test]
fn the_bars_to_the_next_cue_turn_red_from_the_chosen_warning() {
    let mut h = Harness::new("next-cue-warning");
    let id = track_with_map(&mut h);
    load(&mut h, id);
    let danger = crate::theme::get(&h.ctx).danger;
    // The whole track is 10 bars: the next cue is within 32 at any time.
    h.app.settings.section_warning_bars = 32;
    frame_with(&mut h, Vec::new());
    let warned = bar_readouts(&frame_with(&mut h, Vec::new()));
    assert!(!warned.is_empty(), "the header shows the bars ahead");
    assert!(warned.iter().all(|&c| c == danger), "{warned:?}");
    h.app.settings.section_warning_bars = 0;
    frame_with(&mut h, Vec::new());
    let off = bar_readouts(&frame_with(&mut h, Vec::new()));
    assert_ne!(off, [], "the header shows the bars ahead");
    assert!(off.iter().all(|&c| c != danger), "{off:?}");
}

#[test]
fn the_next_cue_warning_loads_snapped_and_files_without_it_get_eight_bars() {
    let (s, rejected) = Settings::from_json(r#"{"section_warning_bars": 12, "deck_count": 4}"#);
    assert_eq!(rejected, Vec::<String>::new());
    assert_eq!(s.section_warning_bars, 16);
    assert_eq!(s.deck_count, 4, "the rest is kept");
    let (off, _) = Settings::from_json(r#"{"section_warning_bars": 0}"#);
    assert_eq!(off.section_warning_bars, 0, "off stays off");
    let (earlier, rejected) = Settings::from_json(r#"{"end_warning_s": 60.0}"#);
    assert_eq!(rejected, Vec::<String>::new());
    assert_eq!(
        earlier.section_warning_bars,
        crate::next_cue::DEFAULT_WARNING_BARS
    );
    let (unreadable, rejected) = Settings::from_json(r#"{"section_warning_bars": -3}"#);
    assert_eq!(rejected, ["section_warning_bars"]);
    assert_eq!(
        unreadable.section_warning_bars,
        crate::next_cue::DEFAULT_WARNING_BARS
    );
}
