//! What the FX units are set to (each unit's mode, its effects, its
//! routing) goes with a saved layout and comes back after a restart, and a
//! layout saved before it held them leaves the units as they are.

use fades_control::{Action, Trigger};
use fades_engine::{EffectKind, FX_SLOTS, FX_UNITS, FxMode, FxRouting};

use super::Harness;
use crate::App;
use crate::fx_menu::Entry;
use crate::layouts::{ScreenLayout, add};
use crate::prefs::Settings;

type Effects = [[EffectKind; FX_SLOTS]; FX_UNITS];

/// Unit 1 in Group with three effects, unit 2 in Single on Flanger.
fn club_effects() -> Effects {
    let mut e = [[EffectKind::None; FX_SLOTS]; FX_UNITS];
    e[0] = [EffectKind::Delay, EffectKind::Reverb, EffectKind::Gater];
    e[1][0] = EffectKind::Flanger;
    e
}

/// The units as the FX row's right-click panel sets them, then effects.
fn set_units(h: &mut Harness, modes: [FxMode; 2], effects: &Effects) {
    for (unit, mode) in modes.into_iter().enumerate() {
        let mut out = Vec::new();
        Entry::Mode { unit, mode }.apply(&mut h.app.settings, &mut h.app.fx, &mut out);
        h.app.outbox.extend(out);
    }
    let mut out = Vec::new();
    h.app.fx.set_effects(effects, &mut out);
    h.app.outbox.extend(out);
    for _ in 0..3 {
        h.frame();
    }
}

/// The settings file as the app writes it at quit, read back by a new
/// start of the app.
fn restarted(h: &mut Harness, name: &str) -> Harness {
    let state = h.app.engine_state();
    h.app.settings.status = h.app.current_status(&state);
    let text = serde_json::to_string_pretty(&h.app.with_real_deck_sizes(h.app.settings.clone()))
        .expect("the settings write");
    let (settings, rejected) = Settings::from_json(&text);
    assert!(rejected.is_empty(), "rejected: {rejected:?}");
    started(settings, name)
}

fn started(settings: Settings, name: &str) -> Harness {
    let dir = std::env::temp_dir().join(format!("fades-app-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("the test folder");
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
    let mut h = Harness {
        app,
        renderer,
        ctx: eframe::egui::Context::default(),
        dir,
        screen: eframe::egui::vec2(1500.0, 860.0),
    };
    for _ in 0..3 {
        h.frame();
    }
    h
}

fn units(h: &Harness) -> ([FxMode; FX_UNITS], Effects) {
    (h.app.fx.modes(), h.app.fx.effects())
}

#[test]
fn the_units_modes_and_effects_come_back_after_a_restart() {
    let mut h = Harness::new("fx-setup-restart");
    h.frame();
    set_units(&mut h, [FxMode::Group, FxMode::Single], &club_effects());
    // Unit 2 on, its dry/wet and first knob moved.
    let state = h.app.engine_state();
    h.app
        .execute(Action::FxOn { unit: 1 }, Trigger::Press, &state);
    h.app
        .execute(Action::FxDryWet { unit: 1 }, Trigger::Set(0.4), &state);
    h.app.execute(
        Action::FxKnob { unit: 1, knob: 0 },
        Trigger::Set(0.7),
        &state,
    );
    h.frame();
    let before = units(&h);
    assert_eq!(before.0[..2], [FxMode::Group, FxMode::Single]);
    assert_eq!(before.1, club_effects());
    let whole = h.app.fx.status();
    assert_ne!(whole, App::offline().0.fx.status(), "unit 2 was set up");
    let mut next = restarted(&mut h, "fx-setup-restart-next");
    assert_eq!(units(&next), before);
    assert_eq!(next.app.fx.status(), whole, "knobs, ON and assignments too");
    let mut again = restarted(&mut next, "fx-setup-restart-again");
    assert_eq!(units(&again), before, "and after a second restart");
    // The engine runs what the screen shows.
    again.until_engine("the engine's units", |state| {
        state.fx.units[0].mode == FxMode::Group && state.fx.units[1].mode == FxMode::Single
    });
}

#[test]
fn the_units_modes_come_back_from_the_settings_alone() {
    let mut h = Harness::new("fx-setup-modes");
    h.frame();
    let effects = h.app.fx.effects();
    set_units(&mut h, [FxMode::Group, FxMode::Single], &effects);
    // A mapped control turns unit 1 to Single and back: the settings follow.
    let state = h.app.engine_state();
    h.app
        .execute(Action::FxMode { unit: 0 }, Trigger::Delta(1.0), &state);
    h.frame();
    assert_eq!(h.app.settings.fx_panel_mode[0], FxMode::Single);
    h.app
        .execute(Action::FxMode { unit: 0 }, Trigger::Delta(-1.0), &state);
    h.frame();
    assert_eq!(
        h.app.settings.fx_panel_mode[..2],
        [FxMode::Group, FxMode::Single],
        "saved as the User set them"
    );
    // The settings file without the session's FX state.
    h.app.settings.status.fx = None;
    let text = serde_json::to_string_pretty(&h.app.settings).expect("the settings write");
    let (mut settings, rejected) = Settings::from_json(&text);
    assert!(rejected.is_empty(), "rejected: {rejected:?}");
    settings.status.fx = None;
    let mut next = started(settings, "fx-setup-modes-next");
    assert_eq!(next.app.fx.modes()[..2], [FxMode::Group, FxMode::Single]);
    next.until_engine("the engine's units", |state| {
        state.fx.units[0].mode == FxMode::Group && state.fx.units[1].mode == FxMode::Single
    });
}

#[test]
fn the_settings_modes_win_over_the_session_s_at_start() {
    let mut h = Harness::new("fx-setup-modes-win");
    h.frame();
    let effects = h.app.fx.effects();
    set_units(&mut h, [FxMode::Single, FxMode::Single], &effects);
    let state = h.app.engine_state();
    h.app.settings.status = h.app.current_status(&state);
    let mut settings = h.app.settings.clone();
    settings.fx_panel_mode[1] = FxMode::Group;
    let next = started(settings, "fx-setup-modes-win-next");
    assert_eq!(next.app.fx.modes()[..2], [FxMode::Single, FxMode::Group]);
}

#[test]
fn an_old_settings_file_s_modes_load() {
    let (settings, rejected) = Settings::from_json(
        r#"{"fx_units": 2, "fx_panel_mode": ["Single", "Single", "Group", "Group"]}"#,
    );
    assert!(rejected.is_empty(), "rejected: {rejected:?}");
    let h = started(settings, "fx-setup-old-settings");
    assert_eq!(h.app.fx.modes()[..2], [FxMode::Single, FxMode::Single]);
}

/// Layouts "Club" (the club's effects) and "Home" (other effects), each
/// saved from the screen.
fn club_and_home(name: &str, auto_save: bool) -> Harness {
    let mut h = Harness::new(name);
    h.app.settings.auto_save_layouts = auto_save;
    h.frame();
    let mut home = [[EffectKind::None; FX_SLOTS]; FX_UNITS];
    home[0][0] = EffectKind::Reverb;
    home[1][0] = EffectKind::Gater;
    for (layout, modes, effects) in [
        ("Club", [FxMode::Group, FxMode::Single], club_effects()),
        ("Home", [FxMode::Single, FxMode::Single], home),
    ] {
        set_units(&mut h, modes, &effects);
        let (screen, setup) = (ScreenLayout::of(&h.app.settings), h.app.deck_setup());
        add(&mut h.app.settings.layouts, layout, screen, setup).unwrap();
    }
    h
}

/// The units' effects each layout holds.
fn saved_effects(h: &Harness) -> Vec<Effects> {
    h.app
        .settings
        .layouts
        .iter()
        .map(|l| l.setup.effects.unwrap())
        .collect()
}

#[test]
fn switching_layouts_brings_their_effects_and_leaves_the_modes() {
    let mut h = club_and_home("fx-setup-switch", false);
    let saved = saved_effects(&h);
    let effects = h.app.fx.effects();
    set_units(&mut h, [FxMode::Single, FxMode::Group], &effects);
    for i in [0, 1, 0, 1] {
        h.app.switch_layout(i);
        h.frame();
        h.frame();
        assert_eq!(h.app.fx.effects(), saved[i], "layout {i}");
        assert_eq!(
            h.app.fx.modes()[..2],
            [FxMode::Single, FxMode::Group],
            "the modes as the User set them, layout {i}"
        );
        assert_eq!(
            h.app.settings.fx_panel_mode[..2],
            [FxMode::Single, FxMode::Group]
        );
        assert_eq!(h.app.active_layout(), Some(i));
    }
}

#[test]
fn a_restart_keeps_the_layout_loaded_and_its_changes() {
    let mut h = club_and_home("fx-setup-layout-restart", true);
    h.app.switch_layout(0);
    h.frame();
    assert_eq!(h.app.layout_name_shown(), "Club");
    // Unit 2's effect changed: the screen is no longer the saved Club.
    let mut effects = h.app.fx.effects();
    effects[1][0] = EffectKind::Reverb;
    let modes = h.app.fx.modes();
    set_units(&mut h, [modes[0], modes[1]], &effects);
    let changed = units(&h);
    let mut next = restarted(&mut h, "fx-setup-layout-restart-next");
    assert_eq!(units(&next), changed, "the units as they were at quit");
    // Tab after the restart: the layout after Club, and Club, left with
    // auto save on, takes the change made to it before the restart.
    next.app.next_layout();
    next.frame();
    assert_eq!(next.app.layout_name_shown(), "Home");
    assert_eq!(
        next.app.settings.layouts[0].setup.effects,
        Some(effects),
        "Club saved as left"
    );
    next.app.next_layout();
    next.frame();
    assert_eq!(next.app.layout_name_shown(), "Club");
    assert_eq!(next.app.fx.effects(), effects);
}

#[test]
fn a_layout_saved_without_the_units_leaves_them_as_they_are() {
    let mut h = Harness::new("fx-setup-old-layout");
    h.frame();
    let mut routed = club_effects();
    routed[2][1] = EffectKind::Reverb;
    set_units(&mut h, [FxMode::Group, FxMode::Single], &routed);
    h.app.settings.fx_routing[1] = FxRouting::Send;
    h.frame();
    let before = (units(&h), h.app.settings.fx_routing);
    // A layout from a version whose layouts held only the screen.
    let old: crate::layouts::SavedLayout =
        serde_json::from_str(r#"{"name": "Old", "layout": {"deck_count": 4, "show_fx": true}}"#)
            .expect("an earlier layout loads");
    h.app.settings.layouts.push(old);
    h.app.switch_layout(0);
    h.frame();
    h.frame();
    assert_eq!(
        h.app.settings.deck_count, 4,
        "the layout's own part applies"
    );
    assert_eq!(
        (units(&h), h.app.settings.fx_routing),
        before,
        "the units are not reset to the defaults"
    );
    assert_eq!(h.app.layout_name_shown(), "Old");
    // Its first update fills the units in, without the modes.
    let (screen, setup) = (ScreenLayout::of(&h.app.settings), h.app.deck_setup());
    crate::layouts::update(&mut h.app.settings.layouts, "Old", screen, setup);
    let text = serde_json::to_string(&h.app.settings.layouts[0]).unwrap();
    assert!(!text.contains("fx_modes"), "{text}");
    let back: crate::layouts::SavedLayout = serde_json::from_str(&text).unwrap();
    assert_eq!(back.layout.fx_routing, Some(h.app.settings.fx_routing));
    assert_eq!(back.setup.effects, Some(routed));
}

#[test]
fn a_layout_saved_with_the_units_modes_leaves_the_modes_alone() {
    let mut h = Harness::new("fx-setup-layout-with-modes");
    h.frame();
    let effects = h.app.fx.effects();
    set_units(&mut h, [FxMode::Group, FxMode::Group], &effects);
    let old: crate::layouts::SavedLayout = serde_json::from_str(
        r#"{"name": "Modes", "layout": {"deck_count": 4,
            "fx_modes": ["Single", "Single", "Single", "Single"],
            "fx_routing": ["Send", "Insert", "Insert", "Insert"]},
            "setup": {"effects": [["Delay", "None", "None"], ["None", "None", "None"],
            ["None", "None", "None"], ["None", "None", "None"]]}}"#,
    )
    .expect("a layout with the modes loads");
    h.app.settings.layouts.push(old);
    h.app.switch_layout(0);
    h.frame();
    h.frame();
    assert_eq!(h.app.layout_name_shown(), "Modes");
    assert_eq!(h.app.settings.deck_count, 4);
    assert_eq!(
        h.app.settings.fx_routing[0],
        FxRouting::Send,
        "its routing applies"
    );
    assert_eq!(
        h.app.fx.effects()[0][0],
        EffectKind::Delay,
        "its effects apply"
    );
    assert_eq!(h.app.fx.modes()[..2], [FxMode::Group, FxMode::Group]);
    assert_eq!(
        h.app.settings.fx_panel_mode[..2],
        [FxMode::Group, FxMode::Group]
    );
}

#[test]
fn loading_a_controller_profile_or_a_layout_leaves_the_units_modes() {
    let mut h = club_and_home("fx-setup-profile", false);
    h.app.switch_layout(0);
    h.frame();
    let club = units(&h);
    let profiles = fades_control::profile::all();
    assert!(!profiles.is_empty(), "the bundled profiles");
    for profile in &profiles {
        let mut set = fades_control::MappingSet::default();
        set.add_profile(profile, "Profile In", "Profile Out");
        h.app.controls = Some(crate::controls::Controls::detached_with(set));
        for _ in 0..3 {
            h.frame();
        }
        assert_eq!(units(&h), club, "after loading {}", profile.name());
        assert_eq!(h.app.settings.fx_panel_mode, club.0);
    }
    h.app.switch_layout(1);
    h.frame();
    assert_eq!(h.app.fx.modes(), club.0, "a layout leaves the modes");
    h.app.switch_layout(0);
    h.frame();
    assert_eq!(units(&h), club);
}
