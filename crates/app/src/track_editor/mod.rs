//! The Track Editor: a page in the browser's place where one track's
//! beatgrid, helpers and cue points are edited on a deck of its own (the
//! engine's `EDITOR` slot), with its own channel fader, CUE, SYNC, MASTER
//! and a click on its beats.
//!
//! The page asks; the app acts ([`Act`]): every grid change goes through
//! the app's store, so it is saved and undone like the decks' edits.

mod jobs;
mod lanes;
mod look_menu;
mod page;
pub mod rules;
mod stem_lanes;

use std::path::PathBuf;

use fades_analysis::refit::Mode;
use fades_engine::{ClickSound, Command, DeckState, EDITOR, EngineState};
use fades_formats::tempo::TempoMap;

use crate::cue_list::CueEdit;
use crate::deck_view::DeckView;
use crate::grid_edit::GridEdit;

use jobs::{Fitting, Novelty, Refit, StemLanes};
use rules::{HelperChoice, View};
pub use stem_lanes::StemsShown;

/// What the page asks the app to do.
#[derive(Debug)]
pub enum Act {
    /// To the engine as it is (transport, channel, sync, click).
    Engine(Box<Command>),
    /// A grid edit at these seconds: stored, one undo step.
    Edit(GridEdit, f64),
    /// The map while a drag goes on: on the editor's deck only.
    Preview(TempoMap),
    /// The map a drag (or a refit) ends with: stored, one undo step.
    Commit(TempoMap),
    /// A cue point changed.
    Cue(u32, CueEdit),
    /// The track's analysis locked (true) or unlocked.
    Lock(bool),
    /// The track's stems separated, as the browser's Generate Stems does.
    GenerateStems,
    /// The editor's own waveform look (not the decks').
    Look(crate::waveform::WaveLook),
    Undo,
    Redo,
    /// Back to the track list.
    Close,
}

impl Act {
    fn engine(command: Command) -> Self {
        Self::Engine(Box::new(command))
    }
}

/// What the page shows of the app, this frame.
pub struct Facts<'a> {
    pub state: &'a EngineState,
    /// The grid the editor's deck plays, as a map.
    pub map: Option<TempoMap>,
    pub locked: bool,
    /// The track is a guest's: its edits are not kept.
    pub guest: bool,
    pub undo: Option<&'static str>,
    pub redo: Option<&'static str>,
    pub stems: StemFacts,
    /// The editor's own waveform look, and the style it draws with.
    pub look: crate::waveform::WaveLook,
    pub wave: crate::waveform::WaveStyle,
    /// The track's analysed grid and the one it had before, when the beat
    /// grid analysis gave it one.
    pub versions: Option<fades_library::grid_versions::GridVersions>,
}

/// A separation of the track's stems under way.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Separation {
    /// Behind another track's.
    Queued,
    /// This far (0..1).
    Running(f32),
}

/// What the app knows of the stems of the editor's track (all empty while
/// the stems feature is off).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StemFacts {
    /// Its stem file, when it has one.
    pub file: Option<PathBuf>,
    /// A separation of its stems under way.
    pub separating: Option<Separation>,
    /// It can be separated (the browser's Generate Stems).
    pub can_generate: bool,
}

impl Facts<'_> {
    pub fn deck(&self) -> &DeckState {
        &self.state.decks[EDITOR]
    }
}

/// A drag under way on the page.
#[derive(Debug, Clone, PartialEq)]
enum Drag {
    /// A pin, a helper or a stretch's tempo: the map it started from and
    /// the last one shown.
    Map {
        what: rules::Mark,
        from: TempoMap,
        shown: Option<TempoMap>,
    },
    /// A stretch's tempo on the curve (`at_s` in it).
    Tempo {
        at_s: f64,
        bpm: f64,
        from: TempoMap,
        shown: Option<TempoMap>,
    },
    /// A cue point: where it goes on release.
    Cue { id: u32, to_s: f64 },
}

/// The Track Editor's state, kept by the app.
pub struct TrackEditor {
    /// The editor's deck: loading, waveform and cue points as a deck's.
    pub view: DeckView,
    shown: View,
    novelty: Novelty,
    refit: Option<Refit>,
    helper: HelperChoice,
    mode: Mode,
    snap: bool,
    click: bool,
    sound: ClickSound,
    drag: Option<Drag>,
    /// The deck's CUE held down by the pointer.
    cue_held: bool,
    /// The track whose view was set up: a new one starts from its start.
    shown_for: Option<usize>,
    stem_lanes: StemLanes,
    /// What the place of the stems showed on the last frame, and the stem
    /// lanes drawn there, top to bottom.
    pub(crate) stems_drawn: (StemsShown, Vec<eframe::egui::Rect>),
    /// The big waveform and the look panel, while open, as last drawn.
    pub(crate) look_drawn: (Option<eframe::egui::Rect>, Option<eframe::egui::Rect>),
}

impl Default for TrackEditor {
    fn default() -> Self {
        Self {
            view: DeckView::new(EDITOR),
            shown: View::default(),
            novelty: Novelty::default(),
            refit: None,
            helper: HelperChoice::default(),
            mode: Mode::default(),
            snap: true,
            click: false,
            sound: ClickSound::default(),
            drag: None,
            cue_held: false,
            shown_for: None,
            stem_lanes: StemLanes::default(),
            stems_drawn: (StemsShown::Nothing, Vec::new()),
            look_drawn: (None, None),
        }
    }
}

impl TrackEditor {
    /// Forgets the track: a fresh deck view, nothing under way. The click
    /// and the page's choices stay.
    pub fn clear(&mut self) {
        self.view = DeckView::new(EDITOR);
        self.novelty = Novelty::default();
        self.refit = None;
        self.drag = None;
        self.cue_held = false;
        self.shown_for = None;
        self.stem_lanes = StemLanes::default();
        self.stems_drawn = (StemsShown::Nothing, Vec::new());
    }

    /// Takes in finished background work: the novelty curve of the track
    /// held, and a refit's map (`Act::Commit` unless the grid changed
    /// while it ran).
    pub fn poll(&mut self, map: Option<&TempoMap>) -> Option<Act> {
        let audio = self.view.audio().map(|(track, _)| track);
        self.novelty.follow(audio.as_ref());
        let refit = self.refit.as_ref()?;
        match refit.take() {
            Fitting::Working => None,
            Fitting::Lost => {
                self.refit = None;
                crate::toast::warning(crate::i18n::tr("The refit stopped without a grid."));
                None
            }
            Fitting::Done(fitted) => {
                let from = self.refit.take()?.from;
                if map != Some(&from) {
                    // The grid was changed while the refit ran: the newer
                    // edit stands.
                    return None;
                }
                (fitted != from).then_some(Act::Commit(fitted))
            }
        }
    }

    /// The seconds the big waveform shows.
    #[cfg(test)]
    pub(crate) fn window(&self) -> (f64, f64) {
        self.shown.window()
    }

    /// Whether a background job runs (the page then repaints).
    pub fn working(&self) -> bool {
        self.novelty.working() || self.refit.is_some() || self.stem_lanes.working()
    }

    /// Starts a refit of `map` through its helpers, once the novelty
    /// curve is there.
    fn start_refit(&mut self, map: &TempoMap) {
        if let Some(curve) = self.novelty.shared() {
            self.refit = Some(Refit::start(curve, map.clone(), self.mode));
        }
    }

    /// The click on the editor's beats as the engine should have it.
    fn click_command(&self) -> Command {
        Command::EditorClick(self.click.then_some(self.sound))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clearing_keeps_the_pages_choices() {
        let mut editor = TrackEditor {
            click: true,
            sound: ClickSound::Rim,
            snap: false,
            ..TrackEditor::default()
        };
        editor.drag = Some(Drag::Cue { id: 1, to_s: 2.0 });
        editor.clear();
        assert!(editor.drag.is_none());
        assert!(editor.click && !editor.snap);
        assert!(matches!(
            editor.click_command(),
            Command::EditorClick(Some(ClickSound::Rim))
        ));
        assert!(editor.poll(None).is_none(), "no track, nothing to do");
    }
}
