//! The Track Editor through the whole app: opened from a list's menu or a
//! deck's cover, its deck loads and unloads, its edits are stored and
//! undone and reach the decks holding the track.

use fades_engine::{Command, DeckCommand, EDITOR, SyncCommand};
use fades_formats::tempo::{Helper, HelperKind};

use super::Harness;
use crate::browser::BrowserAction;
use crate::grid_edit::GridEdit;
use crate::track_editor::{Act, StemsShown};

/// A track with a 120 BPM grid from 0 s.
fn track_with_grid(h: &mut Harness, name: &str) -> i64 {
    let id = h.tracks(&[name])[0];
    give_grid(h, id);
    id
}

/// Opens the editor with `id` from a list's menu and waits for its deck.
pub(super) fn open_in_editor(h: &mut Harness, id: i64) {
    h.app
        .handle_browser_actions(vec![BrowserAction::EditInTrackEditor(id)]);
    assert!(h.app.browser.editor_page_open(), "the page opens");
    h.until("the editor loads", |app| {
        app.editor.view.track_id() == Some(id)
    });
    h.until_engine("its deck has the track and grid", |state| {
        state.decks[EDITOR].loaded && state.decks[EDITOR].grid.is_some()
    });
    h.frame();
}

#[test]
fn the_menu_opens_the_editor_and_closing_unloads_a_stopped_deck() {
    let mut h = Harness::new("editor-open");
    let id = track_with_grid(&mut h, "A");
    open_in_editor(&mut h, id);
    h.frame();
    assert!(h.app.browser.editor_place().is_some(), "the page is drawn");
    h.app.browser.close_editor_page();
    h.frame();
    h.until_engine("the stopped deck unloads", |state| {
        !state.decks[EDITOR].loaded
    });
    assert_eq!(h.app.editor.view.track_id(), None);
}

#[test]
fn a_playing_editor_deck_plays_on_when_the_page_closes() {
    let mut h = Harness::new("editor-plays");
    let id = track_with_grid(&mut h, "A");
    open_in_editor(&mut h, id);
    h.app.outbox.push(Command::Deck(EDITOR, DeckCommand::Play));
    h.app.flush();
    h.until_engine("the editor plays", |state| state.decks[EDITOR].playing);
    h.app.browser.close_editor_page();
    for _ in 0..3 {
        h.frame();
    }
    let state = h.app.engine_state();
    assert!(state.decks[EDITOR].loaded && state.decks[EDITOR].playing);
    h.app.outbox.push(Command::Deck(EDITOR, DeckCommand::Pause));
    h.app.flush();
    h.until_engine("stopped, it unloads", |state| !state.decks[EDITOR].loaded);
}

#[test]
fn a_decks_cover_dropped_on_the_editor_brings_its_track() {
    let mut h = Harness::new("editor-cover");
    let id = track_with_grid(&mut h, "A");
    h.app.load_from_library(1, id);
    h.until("deck B loads", |app| app.decks[1].track_id() == Some(id));
    h.app
        .handle_browser_actions(vec![BrowserAction::EditDeckInTrackEditor(1)]);
    assert!(h.app.browser.editor_page_open());
    h.until("the editor has deck B's track", |app| {
        app.editor.view.track_id() == Some(id)
    });
}

#[test]
fn an_editor_edit_is_stored_once_undone_and_reaches_the_decks() {
    let mut h = Harness::new("editor-edit");
    let id = track_with_grid(&mut h, "A");
    h.app.load_from_library(0, id);
    h.until("deck A loads", |app| app.decks[0].track_id() == Some(id));
    open_in_editor(&mut h, id);
    let bpm = |h: &Harness| h.app.browser.library_track(id).unwrap().bpm;

    h.app.editor_act(Act::Edit(GridEdit::SetBpm(128.0), 1.0));
    h.app.flush();
    assert_eq!(bpm(&h), Some(128.0));
    assert_eq!(h.app.undo.undo_label(), Some("Change Tempo"));
    h.until_grid(EDITOR, "the editor plays the new grid", |g| {
        (g.bpm() - 128.0).abs() < 1e-9
    });
    h.until_grid(0, "and so does deck A", |g| (g.bpm() - 128.0).abs() < 1e-9);

    // A drag shows on the editor only; its end is stored once.
    let map = h.grid(EDITOR).unwrap().to_map().unwrap();
    let dragged = map.with_bpm_at(1.0, 126.0).unwrap();
    h.app.editor_act(Act::Preview(dragged.clone()));
    h.app.flush();
    assert_eq!(bpm(&h), Some(128.0), "nothing stored while dragging");
    h.app.editor_act(Act::Commit(dragged));
    h.app.flush();
    assert_eq!(bpm(&h), Some(126.0));
    h.app.undo();
    h.app.flush();
    assert_eq!(bpm(&h), Some(128.0), "one step for the drag");

    let helper = Helper {
        time_s: 2.0,
        kind: HelperKind::Downbeat,
    };
    h.app
        .editor_act(Act::Edit(GridEdit::AddHelper(helper), 2.0));
    h.app.flush();
    let stored = h.app.browser.library_track(id).unwrap().grid_map.unwrap();
    assert_eq!(
        stored.helpers(),
        [helper],
        "the helper is kept with the map"
    );
    assert_eq!(h.app.undo.undo_label(), Some("Change Helpers"));
}

#[test]
fn the_editor_deck_may_lead_as_master() {
    let mut h = Harness::new("editor-master");
    let id = track_with_grid(&mut h, "A");
    open_in_editor(&mut h, id);
    h.app
        .outbox
        .push(Command::Sync(SyncCommand::SetMaster(Some(EDITOR))));
    h.app.flush();
    h.until_engine("the editor leads", |state| {
        state.sync.master == Some(EDITOR)
    });
    for _ in 0..3 {
        h.frame();
    }
    h.app.browser.close_editor_page();
    h.frame();
    h.until_engine("closed, it leads no more", |state| {
        state.sync.master.is_none() && !state.decks[EDITOR].loaded
    });
}

/// Gives library track `id` a 120 BPM grid from 0 s.
fn give_grid(h: &mut Harness, id: i64) {
    let grid = fades_library::AnalysisUpdate {
        bpm: Some(120.0),
        grid_anchor_s: Some(0.0),
        ..fades_library::AnalysisUpdate::default()
    };
    h.app
        .browser
        .library()
        .unwrap()
        .save_analysis(id, &grid)
        .unwrap();
    h.app.browser.refresh_track(id);
}

/// Four lanes under the big waveform, top to bottom, side by side with it.
fn four_lanes(app: &crate::App) -> bool {
    let (shown, lanes) = &app.editor.stems_drawn;
    *shown == StemsShown::Lanes
        && lanes.len() == 4
        && lanes.windows(2).all(|w| w[0].bottom() <= w[1].top())
}

#[test]
fn a_track_with_stems_shows_them_as_four_lanes_in_the_editor() {
    let mut h = Harness::new("editor-stem-lanes");
    let own = h.dir.join("Stems");
    let (id, stems) = super::track_with_stem_place(
        &mut h,
        "stems",
        100,
        fades_library::storage::own_stem_file,
        &own,
    );
    crate::stems::write_stale(&stems, super::RATE as usize);
    give_grid(&mut h, id);
    h.frame();
    assert_eq!(h.app.browser.generated_stems(id), Some(stems));
    open_in_editor(&mut h, id);
    h.until("the editor draws the four stem lanes", four_lanes);
    let state = h.app.engine_state();
    assert!(
        !state.decks[EDITOR].stems,
        "the editor's deck plays the track itself"
    );
}

#[test]
fn without_stems_the_editor_offers_them_and_shows_the_lanes_once_separated() {
    if !fades_separate::supported() {
        return;
    }
    let mut h = Harness::new("editor-stem-offer");
    super::stand_in_stems(&mut h);
    let own = h.dir.join("Stems");
    let (id, _) = super::track_with_stem_place(
        &mut h,
        "plain",
        200,
        fades_library::storage::own_stem_file,
        &own,
    );
    give_grid(&mut h, id);
    open_in_editor(&mut h, id);
    h.until("the editor offers to separate the stems", |app| {
        app.editor.stems_drawn.0 == StemsShown::Offer
    });
    h.app.editor_act(Act::GenerateStems);
    assert!(h.app.browser.stem_jobs().has_track(id), "queued");
    h.until("the lanes come once separated", four_lanes);
}

/// Once its track is decoded, the editor works out its spectrogram, and
/// its big waveform in a spectrogram mode draws from it.
#[test]
fn the_editor_s_waveform_draws_from_the_track_s_spectrogram() {
    use crate::waveform::{WaveLook, WaveMode, spectro};
    let mut h = Harness::new("editor-spectrogram");
    let id = track_with_grid(&mut h, "A");
    open_in_editor(&mut h, id);
    let view = h.app.editor.view.spectro_id("track");
    h.frame();
    assert!(!spectro::drawn(&h.ctx, view), "not in the editor's mode");
    let look = WaveLook {
        mode: WaveMode::FullSpectrogram,
        ..h.app.settings.track_editor_wave
    };
    h.app.editor_act(Act::Look(look));
    h.until("the spectrogram is there", |app| {
        app.editor.view.has_spectrogram()
    });
    h.frame();
    assert!(spectro::drawn(&h.ctx, view), "drawn from it");
}

#[test]
fn the_editor_s_waveform_look_is_its_own() {
    use crate::deck_view::{DeckEvent, LayoutEdit};
    use crate::waveform::{WaveLook, WaveMode, WavePalette, WaveStyle};
    let mut h = Harness::new("editor-look");
    let id = track_with_grid(&mut h, "A");
    open_in_editor(&mut h, id);
    let decks = (h.app.settings.wave_mode, h.app.settings.wave_palette);
    let look = WaveLook {
        mode: WaveMode::Mono,
        palette: WavePalette::Fire,
    };
    h.app.editor_act(Act::Look(look));
    h.frame();
    assert_eq!(h.app.settings.track_editor_wave, look);
    let shown = (h.app.settings.wave_mode, h.app.settings.wave_palette);
    assert_eq!(shown, decks, "the decks keep theirs");
    assert_eq!(WaveStyle::get(&h.ctx).mode, decks.0, "and draw with it");
    let edit = LayoutEdit::WaveMode(WaveMode::Spectrum);
    h.app.handle_deck_events(vec![DeckEvent::Layout(edit)]);
    h.frame();
    assert_eq!(h.app.settings.wave_mode, WaveMode::Spectrum);
    assert_eq!(
        h.app.settings.track_editor_wave, look,
        "the decks' choice leaves the editor's"
    );
}

#[test]
fn a_right_click_on_the_editor_s_waveform_opens_its_look_panel_at_the_pointer() {
    let mut h = Harness::new("editor-look-panel");
    h.screen = eframe::egui::vec2(1416.0, 1400.0);
    h.ctx.set_pixels_per_point(2.0);
    let id = track_with_grid(&mut h, "A");
    open_in_editor(&mut h, id);
    h.frame();
    let wave = h
        .app
        .editor
        .look_drawn
        .0
        .expect("the big waveform is drawn");
    let at = wave.center();
    super::cues::click(&mut h, at, eframe::egui::PointerButton::Secondary);
    h.frame();
    h.frame();
    let panel = h.app.editor.look_drawn.1.expect("the panel opens");
    // The six waveform modes, no palettes.
    assert!(panel.height() < 200.0, "as tall as its buttons: {panel:?}");
    let near = |a: f32, b: f32| (a - b).abs() < 40.0;
    assert!(
        panel.x_range().contains(at.x) || near(panel.left(), at.x) || near(panel.right(), at.x),
        "at the pointer: {panel:?} {at:?}"
    );
    assert!(
        panel.y_range().contains(at.y) || near(panel.top(), at.y) || near(panel.bottom(), at.y),
        "at the pointer: {panel:?} {at:?}"
    );
}
