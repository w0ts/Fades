//! On a wide window the Tagging page's actions stay next to what they act
//! on: the lookup's buttons under the title, the review's beside its list of
//! releases, the fill's beside its summary; none far off at the right.

use eframe::egui::{self, Rect};

use super::cues::click;
use super::layout::frame_with_texts;
use super::{Harness, NoNetwork, OneRelease, retag_harness};

/// The window of the User's screenshot.
const WIDE: egui::Vec2 = egui::vec2(2340.0, 900.0);

fn wide(h: &mut Harness) {
    h.screen = WIDE;
    h.ctx.set_fonts(crate::theme::fonts());
    crate::theme::apply(&h.ctx);
}

/// Where the text `wanted` (or the first text holding it) is drawn.
fn place(texts: &[(String, Rect)], wanted: &str) -> Rect {
    texts
        .iter()
        .find(|(t, _)| t == wanted)
        .or_else(|| texts.iter().find(|(t, _)| t.contains(wanted)))
        .map_or_else(|| panic!("no {wanted} in {texts:?}"), |(_, r)| *r)
}

fn open_tab(h: &mut Harness, tab: &str) -> Vec<(String, Rect)> {
    h.app.browser.open_tagging_page();
    h.frame();
    let texts = frame_with_texts(h);
    click(h, place(&texts, tab).center(), egui::PointerButton::Primary);
    h.frame();
    frame_with_texts(h)
}

#[test]
fn the_lookup_and_review_buttons_sit_near_their_content() {
    use fades_library::retag::discogs::Candidate;
    use fades_library::retag::store::{Answer, Stored};
    let (mut h, ids) = retag_harness("tagging-wide", std::sync::Arc::new(NoNetwork));
    wide(&mut h);
    for (id, confidence) in ids.into_iter().zip([0.4, 0.7]) {
        let stored = Stored {
            track_id: id,
            answer: Answer::Review,
            confidence: Some(confidence),
            found: None,
            candidates: vec![Candidate {
                title: "Aero - Shoulder EP".to_owned(),
                ..Candidate::default()
            }],
            error: String::new(),
            looked_up_at: 0.0,
        };
        h.app
            .browser
            .with_lib_value(|lib| lib.save_lookup(&stored))
            .unwrap();
    }
    let texts = open_tab(&mut h, "REVIEW");
    for action in ["Look up again", "Look Up Tracks", "Keys and Fields…"] {
        let at = place(&texts, action);
        assert!(
            at.right() < WIDE.x / 2.0,
            "{action} near the title, not at the far right: {at:?}"
        );
    }
    let release = place(&texts, "Aero - Shoulder EP");
    for action in ["None of These", "Use This Release"] {
        let at = place(&texts, action);
        assert!(
            at.left() < release.right() + 200.0,
            "{action} beside the releases it acts on: {at:?}, releases end at {}",
            release.right()
        );
        assert!(at.bottom() < release.top(), "{action} above the list");
    }
}

#[test]
fn the_fill_buttons_sit_after_its_summary() {
    let (mut h, [a, _]) = retag_harness("tagging-fill-wide", std::sync::Arc::new(OneRelease));
    wide(&mut h);
    h.app.browser.look_up(&[a]);
    h.until("the lookup ends", |app| !app.browser.retag_running());
    assert!(!h.app.browser.fill_plan(None).is_empty(), "a plan to show");
    let texts = open_tab(&mut h, "FILL");
    for action in ["Discard", "Write to the Library"] {
        let at = place(&texts, action);
        assert!(
            at.right() < WIDE.x / 2.0,
            "{action} after the summary, not at the far right: {at:?}"
        );
    }
}
