//! The deck's pad mode picker and its panel tabs, through the whole app.

use eframe::egui::{self, Rect};
use fades_control::Action;
use fades_control::pad_modes::{MOVE_BEATS, PadMode};

use super::Harness;
use super::cues::{click, frame_with, loaded, texts};
use super::dvs_transport::{learning, places};
use super::layout::themed;
use crate::deck_view::{PAD_HEIGHT, PAD_MODE_WIDTH, PanelTab, SLICE_SIZE_WIDTH};

fn pick(h: &mut Harness, mode: PadMode) {
    h.press(Action::PadMode {
        deck: 0,
        mode: mode.index(),
    });
    h.frame();
    h.frame();
}

/// How many of deck A's slice pads are drawn.
fn slice_pads(h: &Harness) -> usize {
    (0..8)
        .map(|slot| places(h, Action::Slice { deck: 0, slot }).len())
        .sum()
}

#[test]
fn the_pad_mode_list_picks_what_the_deck_s_pads_play() {
    let mut h = learning("pad-mode-list");
    loaded(&mut h);
    h.frame();
    assert_eq!(h.app.decks[0].pad_mode.mode(), PadMode::Hotcues);
    assert_eq!(slice_pads(&h), 0, "hot cues: no slices");
    let cue_8 = places(&h, Action::Hotcue { deck: 0, slot: 7 }).len();
    assert!(cue_8 >= 1, "the hot cue pads");

    pick(&mut h, PadMode::Freeze);
    assert_eq!(h.app.decks[0].pad_mode.mode(), PadMode::Freeze);
    h.until_engine("Freeze freezes the deck", |s| s.decks[0].freeze.is_some());
    h.frame();
    assert_eq!(slice_pads(&h), 8, "the eight slice pads");
    assert_eq!(
        places(&h, Action::Hotcue { deck: 0, slot: 7 }).len(),
        cue_8 - 1,
        "in place of the hot cue pads"
    );

    pick(&mut h, PadMode::BeatJump);
    h.until_engine("leaving Freeze ends it", |s| s.decks[0].freeze.is_none());
    h.frame();
    assert_eq!(h.app.decks[0].pad_mode.mode(), PadMode::BeatJump);
    assert_eq!(slice_pads(&h), 0);
    let back = Action::BeatJump {
        deck: 0,
        beats: -8.0,
    };
    assert_eq!(places(&h, back).len(), 1, "the beat jump pads");

    pick(&mut h, PadMode::Move);
    for beats in MOVE_BEATS {
        let pad = Action::PadMove { deck: 0, beats };
        assert_eq!(places(&h, pad).len(), 1, "the move pad of {beats}");
    }
    let before = h.app.engine_state().decks[0].position_s;
    h.press(Action::PadMove {
        deck: 0,
        beats: 0.25,
    });
    // 120 BPM: a quarter beat is an eighth of a second.
    h.until_engine("a quarter beat on", |s| {
        (s.decks[0].position_s - before - 0.125).abs() < 0.01
    });

    h.press(Action::Freeze { deck: 0 });
    h.frame();
    assert_eq!(h.app.decks[0].pad_mode.mode(), PadMode::Freeze, "FREEZE");
    h.until_engine("frozen", |s| s.decks[0].freeze.is_some());
    h.press(Action::Freeze { deck: 0 });
    h.frame();
    assert_eq!(
        h.app.decks[0].pad_mode.mode(),
        PadMode::Move,
        "the switch again: the mode before"
    );
    h.until_engine("not frozen", |s| s.decks[0].freeze.is_none());
}

#[test]
fn the_pad_mode_picker_is_a_small_icon_whose_list_picks_the_mode() {
    let mut h = themed("pad-mode-picker");
    h.frame();
    h.frame();
    let picker = h.app.decks[0]
        .pickers_drawn
        .0
        .expect("deck A drew its pad mode picker");
    assert!(
        (picker.height() - PAD_HEIGHT).abs() < 0.5 && (picker.width() - PAD_MODE_WIDTH).abs() < 0.5,
        "as tall as the pads, as wide as given: {picker:?}"
    );
    let painted = frame_with(&mut h, Vec::new());
    assert!(
        texts(&painted)
            .iter()
            .all(|(_, r)| !picker.contains(r.center())),
        "an icon, no text"
    );
    assert_eq!(h.app.decks[0].pickers_drawn.1, None, "no slice size");

    click(&mut h, picker.center(), egui::PointerButton::Primary);
    let listed = texts(&frame_with(&mut h, Vec::new()));
    let under = |name: &str| {
        listed
            .iter()
            .find(|(t, r)| {
                t == name
                    && r.top() >= picker.bottom() - 1.0
                    && (r.left() - picker.left()).abs() < 120.0
            })
            .map(|(_, r)| *r)
    };
    for (_, name) in crate::deck_pad_mode::options() {
        assert!(under(name).is_some(), "{name} in the list: {listed:?}");
    }
    let freeze = under("Freeze").expect("Freeze listed");
    click(&mut h, freeze.center(), egui::PointerButton::Primary);
    h.frame();
    h.frame();
    assert_eq!(h.app.decks[0].pad_mode.mode(), PadMode::Freeze);
    let slice = h.app.decks[0]
        .pickers_drawn
        .1
        .expect("Freeze: the slice size list");
    assert!(
        (slice.height() - PAD_HEIGHT).abs() < 0.5 && (slice.width() - SLICE_SIZE_WIDTH).abs() < 0.5,
        "as tall as the pads: {slice:?}"
    );
    let picker = h.app.decks[0].pickers_drawn.0.expect("the picker");
    assert!(slice.left() > picker.right(), "after the picker");
}

#[test]
fn a_freeze_the_deck_ends_by_a_jump_away_goes_back_to_the_mode_before() {
    let mut h = learning("pad-mode-freeze-ends");
    loaded(&mut h);
    pick(&mut h, PadMode::Loops);
    pick(&mut h, PadMode::Freeze);
    h.until_engine("frozen", |s| s.decks[0].freeze.is_some());
    h.press(Action::BeatJump {
        deck: 0,
        beats: 16.0,
    });
    h.until_engine("the jump left the region", |s| s.decks[0].freeze.is_none());
    h.frame();
    assert_eq!(h.app.decks[0].pad_mode.mode(), PadMode::Loops);
}

#[test]
fn the_panel_tabs_are_three_icons_learnable_and_each_opens_its_panel() {
    let mut h = learning("panel-tabs");
    let tabs: Vec<Rect> = (0..3)
        .map(|panel| {
            let found = places(&h, Action::DeckPanel { deck: 0, panel });
            assert_eq!(found.len(), 1, "tab {panel}: {found:?}");
            found[0]
        })
        .collect();
    assert!(tabs[0].right() <= tabs[1].left() && tabs[1].right() <= tabs[2].left());
    assert!((tabs[0].width() - tabs[2].width()).abs() < 0.5, "as wide");
    assert_eq!(
        PanelTab::ALL.map(|t| crate::i18n::tr(t.name())),
        ["Beat jump and move panel", "Cue panel", "Grid panel"],
        "their tooltips"
    );
    h.press(Action::DeckPanel { deck: 0, panel: 2 });
    assert_eq!(h.app.decks[0].panel, Some(PanelTab::Grid));
    h.press(Action::DeckPanel { deck: 0, panel: 0 });
    assert_eq!(h.app.decks[0].panel, Some(PanelTab::Move));
}

#[test]
fn a_decks_pad_mode_is_saved_in_the_settings_not_the_layout() {
    let mut h = learning("pad-mode-saved");
    pick(&mut h, PadMode::Loops);
    assert_eq!(h.app.settings.pad_modes[0], PadMode::Loops);
    assert_eq!(
        h.app.settings.pad_modes[1],
        h.app.decks[1].pad_mode.mode(),
        "the other decks keep theirs"
    );
    let text = serde_json::to_string(&h.app.settings.screen_layout).unwrap_or_default();
    assert!(!text.contains("Loops"), "not in the layout");
}

#[test]
fn a_picked_pad_mode_is_the_decks_mode_after_a_restart() {
    for (n, mode) in [PadMode::Hotcues, PadMode::Loops, PadMode::HotcuesStems]
        .into_iter()
        .enumerate()
    {
        let mut h = learning(&format!("pad-mode-restart-{n}"));
        pick(&mut h, PadMode::Move);
        pick(&mut h, mode);
        let again = super::fx_setup::restarted(&mut h, &format!("pad-mode-again-{n}"));
        assert_eq!(
            again.app.decks[0].pad_mode.mode(),
            mode,
            "{mode:?} after a restart"
        );
        assert_eq!(
            again.app.settings.pad_modes[0], mode,
            "{mode:?} still saved"
        );
    }
}

#[test]
fn a_picked_pad_mode_stays_when_a_track_loads() {
    let mut h = learning("pad-mode-load");
    pick(&mut h, PadMode::Hotcues);
    loaded(&mut h);
    for _ in 0..5 {
        h.frame();
    }
    assert_eq!(
        h.app.decks[0].pad_mode.mode(),
        PadMode::Hotcues,
        "after a load"
    );
    assert_eq!(h.app.settings.pad_modes[0], PadMode::Hotcues);
}

/// What deck A's pad row plays, left to right, read in learn mode.
fn pad_row(h: &mut Harness) -> Vec<Action> {
    let learn = |h: &mut Harness, on| {
        let controls = h.app.controls.as_mut().expect("the app's controls");
        controls.set_learning(on);
        h.frame();
        h.frame();
    };
    learn(h, true);
    let picker = h.app.decks[0].pickers_drawn.0.expect("the picker");
    let targets = h.app.learn_view.targets.iter();
    let mut row: Vec<(f32, Action)> = targets
        .filter(|t| picker.y_range().contains(t.rect.center().y) && t.rect.right() <= picker.left())
        .map(|t| (t.rect.left(), t.action))
        .collect();
    learn(h, false);
    row.sort_by(|a, b| a.0.total_cmp(&b.0));
    row.into_iter().map(|(_, action)| action).collect()
}

/// Picks `mode` in deck A's pad mode list with the mouse.
fn click_mode(h: &mut Harness, mode: PadMode) {
    let picker = h.app.decks[0].pickers_drawn.0.expect("the picker");
    click(h, picker.center(), egui::PointerButton::Primary);
    let listed = texts(&frame_with(h, Vec::new()));
    let entry = listed
        .iter()
        .find(|(t, r)| {
            t == mode.name()
                && r.top() >= picker.bottom() - 1.0
                && (r.left() - picker.left()).abs() < 120.0
        })
        .map(|(_, r)| r.center())
        .expect("the mode listed");
    click(h, entry, egui::PointerButton::Primary);
    h.frame();
    h.frame();
}

#[test]
fn without_its_controller_a_waiting_driver_leaves_the_pad_row_to_the_picked_mode() {
    use fades_control::kontrol::s4mk2;
    use fades_control::pad_modes::ControllerPads;
    let mut h = themed("pad-mode-unplugged");
    let mut controls = crate::controls::Controls::detached();
    let (tx, _rx) = std::sync::mpsc::channel();
    controls.plug(s4mk2::unplugged(tx, Box::new(|| {})).expect("the driver starts"));
    h.app.controls = Some(controls);
    let _stems = super::live_stems_move::deck_with_live_stems(&mut h);
    h.frame();
    let plays = |mode| {
        ControllerPads::of_mode(mode, true)
            .row()
            .map(|pad| pad.action(0))
    };
    for mode in [
        PadMode::HotcuesStems,
        PadMode::BeatJump,
        PadMode::Loops,
        PadMode::Freeze,
        PadMode::Move,
        PadMode::Hotcues,
    ] {
        click_mode(&mut h, mode);
        assert_eq!(h.app.decks[0].pad_mode.mode(), mode);
        assert_eq!(pad_row(&mut h), plays(mode), "the pads of {mode:?}");
    }
    click_mode(&mut h, PadMode::Loops);
    loaded(&mut h);
    h.frame();
    assert_eq!(pad_row(&mut h), plays(PadMode::Loops), "after a load");
}
