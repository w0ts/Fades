//! Preferences taken out: what they set is fixed now, whatever a settings
//! file still carries.

use fades_engine::{Command, MixerCommand};

use crate::App;
use crate::prefs::Settings;

fn headrooms(app: &mut App) -> Vec<u32> {
    app.outbox.clear();
    app.send_mixer_settings();
    app.outbox
        .iter()
        .filter_map(|c| match c {
            Command::Mixer(MixerCommand::Headroom(db)) => Some(db.to_bits()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_engine_gets_the_fixed_headroom_of_each_mixing_mode() {
    let (mut app, _renderer) = App::offline();
    let (old, rejected) = Settings::from_json(
        r#"{"headroom_db": -9.0, "headroom_on_meters": true,
            "external_mixer": {"headroom_db": -6.0, "headroom_on_meters": true}}"#,
    );
    assert_eq!(rejected, Vec::<String>::new());
    app.settings = old;
    assert_eq!(
        headrooms(&mut app),
        [(-3.0f32).to_bits()],
        "the fixed one, once"
    );
    app.settings.external_mixer.on = true;
    assert_eq!(headrooms(&mut app), [0.0f32.to_bits()]);
}

#[test]
fn an_old_track_end_warning_loads_snapped_to_a_choice() {
    let (s, rejected) = Settings::from_json(r#"{"end_warning_s": 52.0, "deck_count": 4}"#);
    assert_eq!(rejected, Vec::<String>::new());
    assert_eq!(s.end_warning_s.to_bits(), 60.0f64.to_bits());
    assert_eq!(s.deck_count, 4, "the rest is kept");
    let (off, _) = Settings::from_json(r#"{"end_warning_s": 0.0}"#);
    assert_eq!(
        off.end_warning_s.to_bits(),
        0.0f64.to_bits(),
        "off stays off"
    );
    let (fresh, _) = Settings::from_json("{}");
    assert_eq!(
        fresh.end_warning_s.to_bits(),
        crate::track_end::DEFAULT_WARNING_S.to_bits()
    );
}

#[test]
fn custom_from_the_deck_menu_opens_its_editor_and_keeps_the_colours() {
    use crate::deck_view::{DeckEvent, LayoutEdit};
    use crate::waveform::WavePalette;

    let (mut app, _renderer) = App::offline();
    let colours = [[1, 2, 3], [4, 5, 6], [7, 8, 9]];
    app.settings.wave_custom = colours;
    app.handle_deck_events(vec![DeckEvent::Layout(LayoutEdit::Palette(
        WavePalette::Fire,
    ))]);
    assert_eq!(app.settings.wave_palette, WavePalette::Fire);
    assert!(!app.palette_editor.open, "a palette of its own");
    app.handle_deck_events(vec![DeckEvent::Layout(LayoutEdit::Palette(
        WavePalette::Custom,
    ))]);
    assert_eq!(app.settings.wave_palette, WavePalette::Custom);
    assert!(app.palette_editor.open, "Custom opens the editor");
    assert_eq!(app.settings.wave_custom, colours, "kept as they are");
}

#[test]
fn an_old_palette_name_loads_as_a_kept_one_with_the_custom_colours() {
    use crate::waveform::WavePalette;

    let (s, rejected) = Settings::from_json(
        r#"{"wave_palette": "Sunset", "wave_custom": [[1, 2, 3], [4, 5, 6], [7, 8, 9]],
            "track_editor_wave": {"palette": "Ocean"}, "deck_count": 4}"#,
    );
    assert_eq!(rejected, Vec::<String>::new());
    assert_eq!(s.wave_palette, WavePalette::Fire);
    assert_eq!(s.track_editor_wave.palette, WavePalette::Ice);
    assert_eq!(s.wave_custom, [[1, 2, 3], [4, 5, 6], [7, 8, 9]]);
    assert_eq!(s.deck_count, 4);
}
