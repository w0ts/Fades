//! The phone's use of the whole screen (backgrounds to the edges, controls
//! inside the safe area, the library's list closer to the corner), the gap
//! under the column's buttons and the REC button at its foot, at the notch's
//! and the home indicator's insets (left and right alike, as the system
//! reports a landscape phone's).

use eframe::egui::{self, epaint::MarginF32};

use super::{Harness, PHONES, phone_of, settle, sized, tablet};
use crate::hub::Slide;
use crate::phone::{PHONE_ZOOM, phone_margins, test_metrics};

/// The iPhone 16 Pro's landscape insets (62 left and right, 21 at the foot)
/// in the app's zoomed points.
fn insets() -> MarginF32 {
    MarginF32 {
        left: 62.0 / PHONE_ZOOM,
        right: 62.0 / PHONE_ZOOM,
        top: 0.0,
        bottom: 21.0 / PHONE_ZOOM,
    }
}

/// One frame with `insets`: the texts it drew (the part inside the clip
/// rectangle of its layer: a scrolled list's rows outside its view are not
/// on the screen) and its filled rectangles.
fn frame(h: &mut Harness, insets: MarginF32) -> (Vec<(String, egui::Rect)>, Vec<egui::Rect>) {
    fn walk(
        s: &egui::Shape,
        clip: egui::Rect,
        t: &mut Vec<(String, egui::Rect)>,
        r: &mut Vec<egui::Rect>,
    ) {
        match s {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, t, r)),
            egui::Shape::Text(x) => {
                let seen = x.galley.rect.translate(x.pos.to_vec2()).intersect(clip);
                if seen.is_positive() {
                    t.push((x.galley.text().to_owned(), seen));
                }
            }
            egui::Shape::Rect(x) if x.fill.a() > 0 => r.push(x.rect),
            _ => {}
        }
    }
    let mut audio = vec![0.0; 2 * 512];
    h.renderer.render(&mut audio, 2, None);
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen)),
        safe_area_insets: Some(egui::SafeAreaInsets(insets)),
        ..egui::RawInput::default()
    };
    let app = &mut h.app;
    let mut out = h.ctx.run_ui(input, |ui| app.frame(ui));
    out.textures_delta.clear();
    let (mut texts, mut rects) = (Vec::new(), Vec::new());
    for clipped in &out.shapes {
        walk(&clipped.shape, clipped.clip_rect, &mut texts, &mut rects);
    }
    (texts, rects)
}

fn settled(h: &mut Harness) -> (Vec<(String, egui::Rect)>, Vec<egui::Rect>) {
    for _ in 0..4 {
        frame(h, insets());
    }
    frame(h, insets())
}

fn screens() -> [(&'static str, bool, Option<Slide>); 4] {
    [
        ("mixer", false, None),
        ("deck", false, Some(Slide::Deck(0))),
        ("main", true, None),
        ("library", false, Some(Slide::Library)),
    ]
}

fn phone_on(w: f32, high: f32, main: bool, slide: Option<Slide>) -> Harness {
    let mut h = phone_of("edges", egui::vec2(w, high));
    h.app.settings.deck_count = 4;
    for deck in &mut h.app.decks {
        deck.live = true;
    }
    settle(&mut h);
    h.app.settings.hub_main = main;
    h.app.hub_slide = slide;
    h
}

#[test]
fn every_phone_screen_is_filled_to_the_screens_edges() {
    for (w, high) in PHONES {
        for (name, main, slide) in screens() {
            let mut h = phone_on(w, high, main, slide);
            let (_, rects) = settled(&mut h);
            let (w, high) = (h.screen.x, h.screen.y);
            for (what, at) in [
                ("left edge", egui::pos2(0.5, high / 2.0)),
                ("right edge", egui::pos2(w - 0.5, high / 2.0)),
                ("foot", egui::pos2(w / 2.0, high - 0.5)),
                ("bottom left", egui::pos2(0.5, high - 0.5)),
                ("bottom right", egui::pos2(w - 0.5, high - 0.5)),
            ] {
                assert!(
                    rects.iter().any(|r| r.contains(at)),
                    "{w}x{high} {name}: nothing filled at the {what}"
                );
            }
        }
    }
}

#[test]
fn controls_stay_inside_the_safe_area_on_every_screen() {
    let m = phone_margins(insets(), test_metrics());
    for (w, high) in PHONES {
        for (name, main, slide) in screens() {
            let mut h = phone_on(w, high, main, slide);
            let (texts, _) = settled(&mut h);
            let screen = h.screen;
            // The covers' placeholders stand in the island's strip.
            let shown: Vec<_> = texts
                .iter()
                .filter(|(t, _)| {
                    !t.is_empty() && t != "♪" && !super::ISLAND_BUTTONS.contains(&t.as_str())
                })
                .collect();
            let left = shown.iter().map(|(_, r)| r.min.x).fold(f32::MAX, f32::min);
            let floor = m.controls.left;
            assert!(left >= floor - 1.0, "{w}x{high} {name}: text at {left}");
            // The column's buttons, at the right, stay left of the right inset.
            for (t, r) in shown
                .iter()
                .filter(|(t, _)| !t.starts_with("Cannot") && t != "Desktop layout")
            {
                if matches!(t.as_str(), "FX" | "Library" | "Main" | "Mixer") {
                    assert!(
                        r.max.x <= screen.x - m.controls.right + 1.0,
                        "{w}x{high} {name}: {t} reaches {}",
                        r.max.x
                    );
                }
                assert!(
                    r.max.y <= screen.y - m.controls.bottom + 1.0 || name == "library",
                    "{w}x{high} {name}: {t} reaches down to {}",
                    r.max.y
                );
            }
        }
    }
}

#[test]
fn a_tablet_keeps_its_whole_safe_area_on_the_library_and_a_screen_without_a_phones_fill() {
    let mut h = tablet("edges-tablet");
    h.app.hub_slide = Some(Slide::Library);
    let (texts, rects) = settled(&mut h);
    let left = texts
        .iter()
        .filter(|(t, _)| !t.is_empty())
        .map(|(_, r)| r.min.x)
        .fold(f32::MAX, f32::min);
    assert!(left >= insets().left - 1.0, "text at {left}");
    // No window-sized rectangle is painted for the margins.
    assert!(
        !rects
            .iter()
            .any(|r| r.width() >= h.screen.x - 1.0 && r.height() >= h.screen.y - 1.0),
        "the tablet draws no full-screen fill"
    );
}

#[test]
fn the_column_has_a_gap_under_its_buttons_and_rec_closes_the_toggles_group() {
    for (w, high) in PHONES {
        let mut h = phone_on(w, high, false, None);
        // The tools are on the column's other side.
        h.app.phone_column = crate::app::PhoneColumn::Tools;
        let (texts, rects) = settled(&mut h);
        let column = h.screen.x - insets().right - 150.0;
        // The column's big buttons (FX, the gear, then the controls), top down.
        let mut tops: Vec<(f32, f32)> = rects
            .iter()
            .filter(|r| r.min.x > column && r.height() >= 30.0 && r.height() < 60.0)
            .map(|r| (r.top(), r.bottom()))
            .collect();
        tops.sort_by(|a, b| a.0.total_cmp(&b.0));
        tops.dedup_by(|a, b| (a.0 - b.0).abs() < 1.0);
        let gaps: Vec<f32> = tops.windows(2).map(|p| p[1].0 - p[0].1).collect();
        assert!(gaps.len() >= 2, "{w}x{high}: buttons {tops:?}");
        let rec = texts
            .iter()
            .find(|(t, r)| t.starts_with('●') && r.min.x > column)
            .expect("REC in the column")
            .1;
        let floor = h.screen.y - phone_margins(insets(), test_metrics()).controls.bottom;
        assert!(rec.bottom() <= floor + 1.0, "REC reaches {}", rec.bottom());
        // REC is in the group of toggles, as wide as its other buttons.
        let snap = texts
            .iter()
            .find(|(t, r)| t == "SNAP" && r.min.x > column)
            .map(|(_, r)| r.center().y);
        if let Some(snap) = snap {
            assert!(rec.center().y >= snap - 1.0, "REC after the first toggles");
        }
    }
}

#[test]
fn the_deck_tabs_stand_over_their_strips_and_mixer_and_library_over_their_columns() {
    for (w, high) in PHONES {
        let mut h = phone_on(w, high, false, None);
        let (texts, rects) = settled(&mut h);
        let tabs: Vec<egui::Rect> = rects
            .iter()
            .copied()
            .filter(|r| r.min.y < 1.0 && (r.height() - 48.0).abs() < 0.5 && r.width() > 20.0)
            .collect();
        // Mixer and Library tabs; the deck tabs are found by their letters
        // (drawn 9 pt left of the tab's centre).
        assert!(tabs.len() >= 2);
        let mut slots = h.app.mixer.slots.clone();
        slots.sort_by(|a, b| a.1.total_cmp(&b.1));
        assert_eq!(slots.len(), 4);
        let mut tabs_sorted: Vec<egui::Rect> = tabs
            .iter()
            .copied()
            .filter(|r| r.min.x > slots[3].2 - 20.0)
            .collect();
        tabs_sorted.sort_by(|a, b| a.min.x.total_cmp(&b.min.x));
        assert_eq!(
            tabs_sorted.len(),
            0,
            "Mixer and Library are in the column {tabs:?}"
        );
        let letters: Vec<f32> = {
            let mut l: Vec<f32> = texts
                .iter()
                .filter(|(t, r)| matches!(t.as_str(), "A" | "B" | "C" | "D") && r.min.y < 30.0)
                .map(|(_, r)| r.center().x)
                .collect();
            l.sort_by(f32::total_cmp);
            l
        };
        assert!(letters.len() >= 2, "{w}x{high}: {letters:?}");
        for x in &letters {
            assert!(
                slots
                    .iter()
                    .any(|s| (x + 9.0 - f32::midpoint(s.1, s.2)).abs() < 3.0),
                "{w}x{high}: tab letter at {x} over no strip {slots:?}"
            );
        }
    }
}

#[test]
fn the_mixers_foot_reaches_the_screen_and_the_master_has_its_fader_and_comp_lim_at_the_foot() {
    for (w, high) in PHONES {
        let mut h = phone_on(w, high, false, None);
        let (texts, _) = settled(&mut h);
        let card = h.app.drawn_rows[0].mixer.as_ref().expect("mixer").card;
        assert!(
            card.bottom() >= h.screen.y - 1.0,
            "{w}x{high}: the strips end at {} of {}",
            card.bottom(),
            h.screen.y
        );
        let comp = texts
            .iter()
            .find(|(t, _)| t == "COMP+LIM" || t == "LIMIT")
            .expect("COMP+LIM")
            .1;
        assert!(
            h.app.mixer.master_meters.len() == 3,
            "the meters are in the strip"
        );
        assert!(
            comp.bottom()
                > h.screen.y
                    - phone_margins(insets(), test_metrics()).controls.bottom
                    - test_metrics().row * 2.0
                    - 22.0,
            "COMP+LIM at the foot: {comp:?}"
        );
        assert!(
            comp.bottom()
                <= h.screen.y - phone_margins(insets(), test_metrics()).controls.bottom + 1.0
        );
        // COMP+LIM is the foot of the master meter strip.
        let strip = h.app.mixer.master_strip.expect("the strip");
        assert!(comp.min.x >= strip.left() - 1.0 && comp.max.x <= strip.right() + 1.0);
        assert!(
            comp.top() >= strip.bottom() - 1.0,
            "under the meters: {comp:?} {strip:?}"
        );
    }
}

#[test]
fn the_phones_rec_button_toggles_the_recording_and_only_the_mixer_screen_has_it() {
    let mut h = phone_on(874.0, 402.0, false, None);
    // The tools are on the column's other side.
    h.app.phone_column = crate::app::PhoneColumn::Tools;
    let (texts, _) = settled(&mut h);
    let rec = texts
        .iter()
        .find(|(t, _)| t.starts_with('●'))
        .expect("REC")
        .1;
    // One REC only: the master strip's own is gone on a phone.
    assert_eq!(texts.iter().filter(|(t, _)| t.starts_with('●')).count(), 1);
    assert!(!h.app.recorder.recording());
    let at = rec.center();
    for pressed in [true, false] {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen)),
            safe_area_insets: Some(egui::SafeAreaInsets(insets())),
            events: vec![
                egui::Event::PointerMoved(at),
                egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..egui::RawInput::default()
        };
        let app = &mut h.app;
        h.ctx
            .run_ui(input, |ui| app.frame(ui))
            .textures_delta
            .clear();
    }
    assert_eq!(
        h.app.rec_ask.as_ref().map(|(_, stopping)| *stopping),
        Some(false),
        "the tap asks before it records"
    );
    assert!(
        !h.app.recorder.recording(),
        "nothing starts under the question"
    );
    h.app.rec_ask = None;
    h.app.settings.confirm_recording = false;
    h.app.request_recording_toggle();
    let status = h.app.recorder.status();
    assert!(
        h.app.recorder.recording() || status.error.is_some(),
        "with the question off the request reaches the recorder's command"
    );
    h.app.finish_recording();
    for (name, main, slide) in [("main", true, None), ("deck", false, Some(Slide::Deck(0)))] {
        let mut o = phone_on(874.0, 402.0, main, slide);
        o.app.phone_column = crate::app::PhoneColumn::Tools;
        let (texts, _) = settled(&mut o);
        assert!(
            texts.iter().any(|(t, _)| t.starts_with('●')),
            "{name}: REC is in the column's tools on every screen"
        );
    }
    // The tablet's mixer keeps the master strip's REC.
    let mut t = sized("rec-tablet", egui::vec2(1180.0, 820.0));
    settle(&mut t);
    let (texts, _) = settled(&mut t);
    assert_eq!(texts.iter().filter(|(t, _)| t.starts_with('●')).count(), 1);
}

/// One frame with the pointer at `at`, pressed or not.
fn point(h: &mut Harness, at: egui::Pos2, pressed: Option<bool>) {
    let mut events = vec![egui::Event::PointerMoved(at)];
    if let Some(pressed) = pressed {
        events.push(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen)),
        safe_area_insets: Some(egui::SafeAreaInsets(insets())),
        events,
        ..egui::RawInput::default()
    };
    let app = &mut h.app;
    h.ctx
        .run_ui(input, |ui| app.frame(ui))
        .textures_delta
        .clear();
}

#[test]
fn the_meter_strip_stands_in_the_right_inset_in_order_and_the_buttons_stop_before_it() {
    use crate::phone::MIN_STRIP_WIDTH;
    for (w, high) in PHONES {
        for (name, main) in [("mixer", false), ("main", true)] {
            let mut h = phone_on(w, high, main, None);
            let corner = crate::phone::metrics(&h.ctx).corner;
            let (texts, _) = settled(&mut h);
            let strip = h.app.mixer.master_strip.expect("the strip");
            let screen = h.screen;
            let edge = screen.x - insets().right.max(MIN_STRIP_WIDTH);
            assert!(
                (strip.left() - edge).abs() < 2.0,
                "{w}x{high} {name}: {strip:?}"
            );
            assert!((strip.right() - screen.x).abs() < 1.0);
            assert!(strip.top() >= corner - 0.5, "{strip:?}");
            assert!(strip.bottom() <= screen.y - corner + 0.5, "{strip:?}");
            assert!(strip.width() >= 36.0);
            let m = &h.app.mixer.master_meters;
            assert_eq!(m.len(), 3, "left, compressor, right");
            assert!(m[0].right() <= m[1].left() && m[1].right() <= m[2].left());
            assert!(
                m.iter()
                    .all(|r| r.left() >= strip.left() && r.right() <= strip.right())
            );
            // Nothing of the column's buttons or the master reaches the strip.
            for (t, r) in texts.iter().filter(|(t, _)| {
                !t.is_empty()
                    && !t.starts_with("Added ")
                    && t != "×"
                    && t != "COMP+LIM"
                    && t != "LIMIT"
            }) {
                assert!(
                    r.max.x <= edge + 1.0,
                    "{w}x{high} {name}: {t} reaches {}",
                    r.max.x
                );
            }
        }
    }
    // Other screens and the tablet have none.
    let mut h = phone_on(874.0, 402.0, false, Some(Slide::Deck(0)));
    settled(&mut h);
    assert!(h.app.mixer.master_strip.is_none());
    let mut t = tablet("strip-tablet");
    settled(&mut t);
    assert!(t.app.mixer.master_strip.is_none());
}

#[test]
fn dragging_the_meter_strip_sets_the_compressor_threshold() {
    use fades_engine::Dynamics;
    for main in [false, true] {
        let mut h = phone_on(874.0, 402.0, main, None);
        h.app.mixer.dynamics = Dynamics::CompressorLimiter;
        settled(&mut h);
        let before = h.app.mixer.compressor_amount;
        let strip = h.app.mixer.master_strip.expect("the strip");
        let from = strip.center();
        point(&mut h, from, Some(true));
        for step in 1..=6 {
            point(&mut h, from - egui::vec2(0.0, 10.0 * step as f32), None);
        }
        point(&mut h, from - egui::vec2(0.0, 60.0), Some(false));
        assert!(
            (h.app.mixer.compressor_amount - before).abs() > 0.01,
            "main={main}: {before} -> {}",
            h.app.mixer.compressor_amount
        );
    }
}

#[test]
fn the_controls_come_within_eight_points_of_the_bottom_edge_and_the_foot_has_the_decks_colour() {
    let edge_margin = test_metrics().edge;
    let margin = phone_margins(insets(), test_metrics()).controls.bottom;
    assert!((margin * PHONE_ZOOM - 8.0).abs() < 0.01);
    for (w, high) in PHONES {
        let mut h = phone_on(w, high, true, None);
        let (_, rects) = settled(&mut h);
        let screen = h.screen;
        // The last deck's card runs down to the very edge, in its own colour,
        // and its controls stand a margin above it.
        let card = h.app.drawn_rows[0]
            .decks
            .last()
            .and_then(|(_, r, _)| *r)
            .expect("a deck");
        assert!(
            (card.bottom() - screen.y).abs() < 1.5,
            "{w}x{high}: card {card:?}"
        );
        let lowest = rects
            .iter()
            .filter(|r| r.width() < 400.0 && r.height() > 4.0 && r.min.x > 60.0 && r.max.x < 800.0)
            .filter(|r| r.bottom() < screen.y - 1.0)
            .map(egui::Rect::bottom)
            .fold(0.0f32, f32::max);
        assert!(
            lowest > screen.y - margin - edge_margin - 8.0 && lowest <= screen.y - 1.0,
            "{w}x{high}: lowest control {lowest} of {}",
            screen.y
        );
    }
    // The mixer screen and the library keep the same margin.
    for (main, slide) in [(false, None), (false, Some(Slide::Library))] {
        let mut h = phone_on(874.0, 402.0, main, slide);
        let (texts, _) = settled(&mut h);
        let low = texts
            .iter()
            .filter(|(t, _)| !t.is_empty() && !t.starts_with("Desktop layout"))
            .map(|(t, r)| (r.bottom(), t.clone()))
            .fold((0.0, String::new()), |a, b| if b.0 > a.0 { b } else { a });
        assert!(
            low.0 <= h.screen.y - edge_margin + 1.0,
            "{low:?} of {} (main={main}, {slide:?})",
            h.screen.y
        );
    }
}

#[test]
fn a_phones_column_switches_between_its_pages_and_its_tools() {
    let (w, high) = PHONES[0];
    let mut h = phone_on(w, high, false, None);
    let (texts, _) = settled(&mut h);
    let has = |texts: &[(String, egui::Rect)], text: &str| texts.iter().any(|(t, _)| t == text);
    assert!(
        has(&texts, "Library") && has(&texts, "Tools"),
        "pages first"
    );
    assert!(!has(&texts, "AUTO"), "the tools are on the other side");
    h.app.phone_column = crate::app::PhoneColumn::Tools;
    let (texts, _) = settled(&mut h);
    assert!(!has(&texts, "Library"), "no page buttons on the tools side");
    assert!(
        has(&texts, "AUTO") && has(&texts, "Pages"),
        "the tools and the way back"
    );
    // The switch is the column's last button, at the bottom of the screen,
    // under the tempo.
    let switch = texts.iter().find(|(t, _)| t == "Pages").map(|(_, r)| *r);
    let tempo = texts
        .iter()
        .find(|(t, _)| t.ends_with(".00"))
        .map(|(_, r)| *r);
    let (switch, tempo) = (switch.expect("the switch"), tempo.expect("the tempo"));
    assert!(switch.top() > tempo.bottom(), "the switch under the tempo");
    assert!(
        switch.bottom() > h.screen.y - 80.0,
        "at the foot: {switch:?} on {:?}",
        h.screen
    );
    // The settings stand beside it on both sides, and open with one tap.
    for side in [
        crate::app::PhoneColumn::Pages,
        crate::app::PhoneColumn::Tools,
    ] {
        h.app.phone_column = side;
        h.app.prefs.open = false;
        let (texts, _) = settled(&mut h);
        let at = |label: &str| texts.iter().find(|(t, _)| t == label).map(|(_, r)| *r);
        let switch = at("Tools").or_else(|| at("Pages")).expect("the switch");
        let gear = h.app.hub_gear;
        assert!(
            gear.left() > switch.right(),
            "{side:?}: {gear:?} {switch:?}"
        );
        assert!((gear.center().y - switch.center().y).abs() < 1.5);
        assert!(gear.width() >= 44.0 && gear.height() >= 36.0, "{gear:?}");
        point(&mut h, gear.center(), Some(true));
        point(&mut h, gear.center(), Some(false));
        assert!(h.app.prefs.open, "{side:?}: one tap opens the settings");
        assert_eq!(h.app.phone_column, side, "and the side stays");
    }
}
