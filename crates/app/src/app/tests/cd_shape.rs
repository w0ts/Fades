//! Decks A and B keep their shape when C and D are added, with a layout
//! as a user may have it (stem lanes, every readout, the FX row, the grid
//! tab on A and B and the cue tab on C and D, no crossfader) in the windows
//! of a 1728 point wide screen and a wider one: every part, control and
//! text of A and B stays where it is, as wide and as tall, while the
//! window has room for both rows; with less room C and D give way first.

use super::Harness;
use super::layout::{frame_with_texts, separate_all, set_row, stem_squares};
use crate::App;
use crate::deck_view::{BigView, DeckParts, DeckSize, PanelTab};
use crate::prefs::Settings;
use eframe::egui::{self, Rect};

const NEAR: f32 = 0.5;

/// Four Full decks with their stem lanes and every readout, A and B with
/// the grid tab, C and D with the cue tab, the FX row with two units, no
/// crossfader, the browser's own status bar off, some features off, a
/// wider tempo range and the decks in different move modes.
fn profile() -> Settings {
    use crate::features::Feature;
    use fades_control::{MoveMode, MoveSize};
    let base = Settings::default();
    // Every readout on: the default's, and the two it leaves off.
    let mut readouts = DeckParts::default().readouts;
    readouts.time_elapsed = true;
    readouts.beats_to_end = true;
    let parts = |panel| DeckParts {
        big_view: BigView::StemLanes,
        stem_controls: None,
        panel,
        readouts,
        ..DeckParts::default()
    };
    let features = [
        Feature::SampleDecks,
        Feature::DrumMachine,
        Feature::LoopRecorder,
    ]
    .into_iter()
    .fold(base.features.clone(), |f, off| f.with(off, false));
    let mut status = base.status.clone();
    let moves = [
        (MoveMode::BeatJump, 6, 8.0, false),
        (MoveMode::Loop, 12, 4.0, false),
        (MoveMode::BeatJump, 8, 4.0, true),
        (MoveMode::BeatJump, 8, 4.0, true),
    ];
    for (deck, (mode, size, beats, synced)) in status.decks.iter_mut().zip(moves) {
        deck.move_mode = mode;
        deck.move_size = MoveSize::try_from(size).expect("a move size");
        deck.loop_beats = beats;
        deck.synced = synced;
    }
    Settings {
        deck_count: 4,
        deck_sizes: [DeckSize::Full; 4],
        deck_parts: [
            parts(PanelTab::Grid),
            parts(PanelTab::Grid),
            parts(PanelTab::Cue),
            parts(PanelTab::Cue),
        ],
        tempo_range: 0.12,
        deck_tempo_ranges: [0.12; 4],
        show_fx: true,
        fx_units: 2,
        show_crossfader: false,
        features,
        status,
        realtime_stems: true,
        snap: false,
        limits: fades_capability::LimitChoices {
            keylock: fades_capability::Choice::Manual(fades_capability::KeylockQuality::Fine),
            ..base.limits
        },
        midi_clock_send: true,
        show_favorites: false,
        wave_mode: crate::waveform::WaveMode::Spectrum,
        wave_zoom_s: 1.9,
        strip_zoom_s: 4.2,
        end_warning_s: 52.0,
        ..base
    }
}

/// The app started with `settings`, as at a launch, with the app's fonts
/// and spacing.
fn started(settings: Settings, name: &str) -> Harness {
    let dir = std::env::temp_dir().join(format!("fades-app-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("the test folder");
    let settings = Settings {
        recordings_dir: dir.join("Recordings"),
        stems_dir: dir.join("Stems"),
        samples_dir: dir.join("Samples"),
        foreign_stems_dir: None,
        ..settings
    };
    let (engine, renderer) = fades_engine::Engine::offline(44_100);
    let mut app = App::build(
        settings,
        Ok(engine),
        crate::kits::KitLibrary::none(),
        crate::browser::Browser::in_memory(),
        false,
    );
    app.controls = Some(crate::controls::Controls::detached());
    app.settings.automation.mode = crate::automation::Mode::Off;
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::theme::fonts());
    crate::theme::apply(&ctx);
    Harness {
        app,
        renderer,
        ctx,
        dir,
        screen: egui::vec2(1728.0, 1084.0),
    }
}

/// What A and B have, in the order it is listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stems {
    /// No track.
    Empty,
    /// Tracks with their stems.
    Given,
    /// Stems separated as the tracks play, none there yet.
    Coming,
    /// Those stems, all there.
    Separated,
}

/// A and B loaded as `stems` says (each step builds on the one before).
fn load(h: &mut Harness, stems: Stems, ids: &[i64]) {
    // The question about the stem model is a window's, not a deck's: over a
    // tall deck its middle would count among the deck's own parts.
    h.app.browser.decline_stem_model();
    match stems {
        Stems::Empty => {}
        Stems::Given => {
            for (deck, &id) in ids.iter().enumerate() {
                h.app.load_from_library(deck, id);
            }
            h.until("A and B loaded", |app| {
                app.decks[..2]
                    .iter()
                    .all(|d| d.track_id().is_some() && !d.is_busy())
            });
            for deck in &mut h.app.decks[..2] {
                deck.give_stems();
            }
        }
        Stems::Coming => {
            for (deck, &id) in ids.iter().enumerate() {
                h.app.load_from_library(deck, id);
            }
            h.until("A and B loaded", |app| {
                app.decks[..2]
                    .iter()
                    .all(|d| d.track_id().is_some() && !d.is_busy())
            });
            h.until_engine("the engine has A and B", |s| {
                s.decks[0].loaded && s.decks[1].loaded
            });
            // Without a model the stems never arrive.
            let ctx = h.ctx.clone();
            for deck in 0..2 {
                h.app.start_live_stems(deck, &ctx);
            }
            h.until("the jobs end without a model", |app| {
                (0..2).all(|d| app.browser.stem_jobs().live_growing(d).is_none())
            });
        }
        Stems::Separated => {
            for deck in 0..2 {
                separate_all(h.app.decks[deck].growing().expect("stems to come"));
            }
        }
    }
}

/// Every rect of deck `deck` as drawn by the last frame and its `texts`:
/// the card, its parts, the waveform, the lanes, the transport and hotcue
/// rows, the tempo column, then every control and every text in the card.
fn rects(h: &Harness, deck: usize, texts: &[(String, Rect)]) -> Vec<(String, Rect)> {
    let view = &h.app.decks[deck];
    let card = view.card_rect().expect("the deck was drawn");
    let mut all = vec![("card".to_owned(), card)];
    all.extend(view.bands.iter().map(|&b| ("part".to_owned(), b)));
    all.extend(view.wave_drawn.map(|w| ("waveform".to_owned(), w)));
    all.extend(
        view.lanes_drawn
            .iter()
            .map(|(l, _)| ("lane".to_owned(), *l)),
    );
    let (transport, hotcues) = view.rows_drawn;
    all.extend(transport.map(|r| ("transport".to_owned(), r)));
    all.extend(hotcues.map(|r| ("hotcues".to_owned(), r)));
    all.extend(view.sides.map(|(_, tempo)| ("tempo".to_owned(), tempo)));
    let order = |a: &Rect, b: &Rect| {
        (a.top(), a.left(), a.width(), a.height())
            .partial_cmp(&(b.top(), b.left(), b.width(), b.height()))
            .expect("numbers")
    };
    // What floats over the deck (the messages that come and go, posted by
    // any test as they are shared; menus) is listed apart: its controls
    // are left out, and the texts under it are compared only when no
    // message hides them (`steady`).
    let floating: Vec<Rect> = h.ctx.memory(|m| {
        m.areas()
            .visible_layer_ids()
            .into_iter()
            .filter(|l| l.order > egui::Order::Middle)
            .filter_map(|l| m.area_rect(l.id))
            .collect()
    });
    let in_deck = |r: &Rect| card.contains(r.center());
    let mut controls: Vec<Rect> = h.ctx.viewport(|v| {
        v.prev_pass
            .widgets
            .layers()
            .filter(|(layer, _)| layer.order <= egui::Order::Middle)
            .flat_map(|(_, widgets)| widgets.iter())
            .map(|w| w.rect)
            .filter(|r| in_deck(r))
            .collect()
    });
    controls.sort_by(order);
    all.extend(controls.into_iter().map(|r| ("control".to_owned(), r)));
    let mut shown: Vec<&(String, Rect)> = texts.iter().filter(|(_, r)| in_deck(r)).collect();
    shown.sort_by(|a, b| order(&a.1, &b.1));
    all.extend(shown.into_iter().map(|(t, r)| (format!("text {t:?}"), *r)));
    all.extend(floating.into_iter().map(|r| (FLOATING.to_owned(), r)));
    all
}

const FLOATING: &str = "floating";

/// `before` and `now` without what floats over the decks in either, nor
/// the texts it hides in either (found by their text and place across, as
/// a shorter deck has them higher).
fn steady(before: &[(String, Rect)], now: &[(String, Rect)]) -> [Vec<(String, Rect)>; 2] {
    let floating: Vec<Rect> = before
        .iter()
        .chain(now)
        .filter(|(n, _)| n == FLOATING)
        .map(|&(_, r)| r)
        .collect();
    let hidden: Vec<(&String, f32)> = before
        .iter()
        .chain(now)
        .filter(|(n, r)| n.starts_with("text") && floating.iter().any(|f| f.contains(r.center())))
        .map(|(n, r)| (n, r.center().x))
        .collect();
    let keep = |(n, r): &&(String, Rect)| {
        n != FLOATING
            && !hidden
                .iter()
                .any(|&(h, x)| h == n && (x - r.center().x).abs() < NEAR)
    };
    [before, now].map(|list| list.iter().filter(keep).cloned().collect())
}

/// Where `now` differs from `before`: any rect that moved or changed size.
fn differences(before: &[(String, Rect)], now: &[(String, Rect)], what: &str) -> Vec<String> {
    let [before, now] = steady(before, now);
    let same =
        |a: Rect, b: Rect| (a.min - b.min).length() < NEAR && (a.max - b.max).length() < NEAR;
    if before.len() != now.len() {
        return vec![format!(
            "{what}: {} rects -> {}: {before:?} -> {now:?}",
            before.len(),
            now.len()
        )];
    }
    before
        .iter()
        .zip(&now)
        .filter(|(a, b)| a.0 != b.0 || !same(a.1, b.1))
        .map(|(a, b)| format!("{what}: {} {:?} -> {} {:?}", a.0, a.1, b.0, b.1))
        .collect()
}

/// A and B as drawn (every rect), and the first row's mixer card.
type Drawn = ([Vec<(String, Rect)>; 2], Rect);

/// Draws `count` decks with C and D's `panel` open, and returns A and B.
fn drawn(h: &mut Harness, count: usize, panel: Option<PanelTab>, what: &str) -> Drawn {
    h.app.settings.deck_count = count;
    set_row(h, 1, DeckSize::Full, panel);
    h.frame();
    h.frame();
    let texts = frame_with_texts(h);
    for deck in 0..2 {
        let view = &h.app.decks[deck];
        if view.shape().stems {
            // The stems' controls stay in the big view, never on a row of
            // their own.
            let big = view.bands[2];
            let card = view.card_rect().expect("drawn");
            let names = stem_squares(h, view, card);
            assert_eq!(names.len(), fades_engine::STEMS, "{what}: deck {deck}");
            for name in names {
                assert!(
                    big.contains_rect(name),
                    "{what}: deck {deck}'s {name:?} in the big view {big:?}"
                );
            }
        }
    }
    let mixer = h.app.drawn_rows[0].mixer.expect("a mixer").card;
    ([0, 1].map(|d| rects(h, d, &texts)), mixer)
}

/// The window sizes of a 1728 point wide screen (full screen, a maximised
/// window under the menu bar and the notch) and of a wider one.
const WINDOWS: [(f32, f32); 5] = [
    (1728.0, 1117.0),
    (1728.0, 1084.0),
    (1728.0, 1079.0),
    (1728.0, 1052.0),
    (2576.0, 1105.0),
];

#[test]
fn with_this_layout_c_and_d_leave_every_rect_of_a_and_b_as_it_is() {
    // With the tracks' stems given, coming and separated, and with no
    // track: two decks, four, and four with C and D's cue or grid panel
    // open draw A and B the same, every part, control and text at the same
    // place and size, and A and B's mixer too.
    let mut problems = Vec::new();
    let mut h = started(profile(), "cd-shape");
    let ids = h.tracks(&["a", "b"]);
    for stems in [Stems::Empty, Stems::Given] {
        if stems == Stems::Given {
            load(&mut h, stems, &ids);
        }
        problems.extend(window_problems(&mut h, stems));
    }
    let mut h = started(profile(), "cd-shape-coming");
    let ids = h.tracks(&["a", "b"]);
    for stems in [Stems::Coming, Stems::Separated] {
        load(&mut h, stems, &ids);
        problems.extend(window_problems(&mut h, stems));
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// What differs in A and B between two decks and four in each window.
fn window_problems(h: &mut Harness, stems: Stems) -> Vec<String> {
    let mut problems = Vec::new();
    for (width, height) in WINDOWS {
        h.screen = egui::vec2(width, height);
        let what = format!("{width}x{height}, {stems:?}");
        let (two, two_mixer) = drawn(h, 2, None, &what);
        for panel in [None, Some(PanelTab::Cue), Some(PanelTab::Grid)] {
            let what = format!("{what}, C and D's panel {panel:?}");
            let (four, four_mixer) = drawn(h, 4, panel, &what);
            assert_eq!(h.app.drawn_rows.len(), 2, "{what}: C and D's row");
            for deck in 0..2 {
                let what = format!("{what}, deck {deck}");
                problems.extend(differences(&two[deck], &four[deck], &what));
            }
            if two_mixer != four_mixer {
                problems.push(format!("{what}: mixer {two_mixer:?} -> {four_mixer:?}"));
            }
        }
    }
    problems
}

/// Where `now` differs from `before` across: each rect, from the card's
/// left edge, keeps its middle, and gets no wider (a knob in a shorter
/// lane may get narrower in its place).
fn across_differences(
    before: &[(String, Rect)],
    now: &[(String, Rect)],
    what: &str,
) -> Vec<String> {
    let across = |rects: &[(String, Rect)]| -> Vec<(String, f32, f32)> {
        let left = rects.first().map_or(0.0, |r| r.1.left());
        let mut all: Vec<(String, f32, f32, f32)> = rects
            .iter()
            .map(|(n, r)| (n.clone(), r.center().x - left, r.width(), r.top()))
            .collect();
        // Left to right, then top to bottom: a shorter deck keeps the order.
        all.sort_by(|a, b| {
            (&a.0, (a.1 * 8.0).round(), a.3)
                .partial_cmp(&(&b.0, (b.1 * 8.0).round(), b.3))
                .expect("numbers")
        });
        all.into_iter().map(|(n, x, w, _)| (n, x, w)).collect()
    };
    let [before, now] = steady(before, now);
    let (before, now) = (across(&before), across(&now));
    let moved = before.len() != now.len()
        || before
            .iter()
            .zip(&now)
            .any(|(b, n)| b.0 != n.0 || (b.1 - n.1).abs() > NEAR || n.2 > b.2 + NEAR);
    if moved {
        vec![format!("{what}: across {before:?} -> {now:?}")]
    } else {
        Vec::new()
    }
}

#[test]
fn in_a_shorter_window_c_and_d_give_way_before_a_and_b() {
    // From a window too short for both rows down to a much shorter one:
    // C and D's waveforms get shorter first; once A and B's do too, they
    // keep every part's place across and width, and the stems' controls
    // stay in their big view.
    let mut h = started(profile(), "cd-shape-short");
    let ids = h.tracks(&["a", "b"]);
    load(&mut h, Stems::Given, &ids);
    let mut shortened = [false; 2];
    for step in 0..=20_u8 {
        let height = 1100.0 - 20.0 * f32::from(step);
        h.screen = egui::vec2(1728.0, height);
        let what = format!("1728x{height}");
        let (two, _) = drawn(&mut h, 2, None, &what);
        let (four, _) = drawn(&mut h, 4, None, &what);
        let [a, c] = [0, 2].map(|d| h.app.decks[d].compact);
        assert!(!a || c, "{what}: C gives way before A");
        shortened = [shortened[0] || c, shortened[1] || a];
        for deck in 0..2 {
            let what = format!("{what}, deck {deck}");
            // A and B shortened keep every part, control and text across;
            // otherwise they are exactly as with two decks.
            let problems = if a {
                across_differences(&two[deck], &four[deck], &what)
            } else {
                differences(&two[deck], &four[deck], &what)
            };
            assert!(problems.is_empty(), "{}", problems.join("\n"));
        }
    }
    assert_eq!(shortened, [true, true], "both cases met");
}
