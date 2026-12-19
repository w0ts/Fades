//! A deck's track surviving an audio restart. A new engine starts empty, but
//! the view still holds what it needs to load the track again at once: the
//! decoded audio (the decks resample it to the new rate), the grid, the cues.
//! What the old engine's deck held (position, loop, tempo, key) is read from
//! its last state and sent after the load; a deck that played goes on from
//! there once all are loaded (`audio_watch::gap`).

use std::sync::Arc;

use fades_engine::{
    Command, DeckCommand, DeckState, Grid, HOTCUES, HotcuePoint, LoopRange, StemMaster,
};

use super::{DeckView, LoadRequest, Loaded, prepare};

/// What a deck hands to the engine that comes next.
pub(crate) enum Kept {
    /// The track was still decoding: it loads again from its file.
    Reload(Box<LoadRequest>),
    /// The track is decoded: the new engine gets it as it is.
    Whole(Box<Whole>),
}

impl Kept {
    /// Whether the track goes on where it was, not from its start.
    pub(crate) fn whole(&self) -> bool {
        matches!(self, Self::Whole(_))
    }
}

pub(crate) struct Whole {
    loaded: Loaded,
    state: DeckState,
    grid: Option<Grid>,
    tempo_fader: f32,
    stem_controls: [fades_engine::StemControls; fades_engine::STEMS],
    automatic: crate::automatic_cues::Marks,
}

/// The commands that put a deck back as it was, once its track is loaded:
/// its cue and hotcues, tempo, keylock, key, loop, and last the position. The
/// deck is not started here.
pub(crate) fn restore_commands(
    state: &DeckState,
    hotcues: [Option<HotcuePoint>; HOTCUES],
) -> Vec<DeckCommand> {
    let mut commands = vec![
        DeckCommand::RestoreCues {
            cue_s: Some(state.cue_s).filter(|c| c.is_finite()),
            hotcues,
        },
        DeckCommand::SetKeylock(state.keylock),
        DeckCommand::SetKeyAdjust(state.key_adjust),
    ];
    if let (Some(start_s), Some(end_s)) = (state.loop_start_s, state.loop_end_s) {
        commands.push(DeckCommand::SetLoop(Some(LoopRange {
            start_s,
            end_s,
            active: state.loop_active,
        })));
    }
    if state.position_s.is_finite() && state.position_s > 0.0 {
        commands.push(DeckCommand::Seek {
            seconds: state.position_s,
        });
    }
    commands
}

/// What waits a frame after the load: the sync takes a track loaded while
/// nothing plays back to its own tempo on the first pass, so the tempo the
/// deck had is sent after it.
pub(crate) fn later_commands(state: &DeckState) -> Vec<DeckCommand> {
    vec![DeckCommand::SetTempo(state.tempo)]
}

impl DeckView {
    /// Whether the deck holds a track (decoded or still decoding).
    pub(crate) fn has_track(&self) -> bool {
        self.loaded.is_some()
    }

    /// Takes the deck's track for the next engine, with `state` (what the
    /// old engine's deck last held), with the stems separated so far while
    /// its separation runs. `None`: nothing to keep, or no audio to hand
    /// over.
    pub(crate) fn keep(&mut self, state: &DeckState) -> Option<Kept> {
        // Still decoding: it loads again. Decoded and only analysing: the
        // track is whole, and what the analysis finds is left for next time.
        if let Some(loading) = self.loading.as_ref().filter(|l| !l.decoded) {
            return Some(Kept::Reload(Box::new(LoadRequest::clone(&loading.request))));
        }
        let loaded = self.loaded.as_ref()?;
        let streamed = loaded.streamed.as_ref();
        let stem_audio =
            loaded.stem_audio.is_some() || streamed.is_some_and(|s| s.play.layers() > 1);
        let stems_ok = loaded.stems.is_none()
            || loaded.growing.is_some()
            || (stem_audio && loaded.stem_settings.is_some());
        let audio = loaded.audio.is_some() || streamed.is_some();
        if !audio || !stems_ok {
            return None;
        }
        self.loading = None;
        Some(Kept::Whole(Box::new(Whole {
            loaded: self.loaded.take()?,
            state: *state,
            grid: self.grid.take(),
            tempo_fader: self.tempo_fader,
            stem_controls: self.stem_controls,
            automatic: std::mem::take(&mut self.automatic),
        })))
    }

    /// Gives the deck what `keep` took from the view before it, loading it on
    /// the engine that runs at `rate` (the commands go to `out`).
    pub(crate) fn adopt(
        &mut self,
        kept: Kept,
        rate: u32,
        out: &mut Vec<Command>,
        later: &mut Vec<Command>,
    ) {
        match kept {
            Kept::Reload(mut request) => {
                request.output_rate = rate;
                self.load(*request);
            }
            Kept::Whole(whole) => self.adopt_whole(*whole, rate, out, later),
        }
    }

    fn adopt_whole(
        &mut self,
        whole: Whole,
        rate: u32,
        out: &mut Vec<Command>,
        later: &mut Vec<Command>,
    ) {
        let Whole {
            loaded,
            state,
            grid,
            tempo_fader,
            stem_controls,
            automatic,
        } = whole;
        self.tempo_fader = tempo_fader;
        self.stem_controls = stem_controls;
        self.automatic = automatic;
        let head = |settings| crate::stems::StemHead {
            master: Box::new(StemMaster::new(&settings, f64::from(rate))),
            settings,
            info: loaded.stems.clone().unwrap_or_default(),
        };
        // A deck playing from flash takes the same files on.
        let (material, head) = match (&loaded.stem_audio, loaded.stem_settings, &loaded.streamed) {
            (_, settings, Some(s)) => (
                prepare::Audio::Streamed(s.clone()),
                settings.filter(|_| s.play.layers() > 1).map(head),
            ),
            (Some(stems), Some(settings), None) => (
                prepare::Audio::Stems(Arc::clone(stems)),
                Some(head(settings)),
            ),
            (_, _, None) => match loaded.audio.clone() {
                Some(audio) => (prepare::Audio::Track(audio), None),
                None => return,
            },
        };
        self.send_load(material, head, out);
        // Stems still being separated go on top of the mix just loaded.
        if let Some(growing) = &loaded.growing {
            out.push(self.deck(DeckCommand::Grow(growing.stems())));
            self.send_stem_controls(out);
        }
        if let Some(grid) = grid {
            let command = self.set_grid(Some(grid));
            out.push(command);
        }
        let index = self.index;
        out.extend(
            restore_commands(&state, loaded.cues.hotcues())
                .into_iter()
                .map(|command| Command::Deck(index, command)),
        );
        later.extend(
            later_commands(&state)
                .into_iter()
                .map(|command| Command::Deck(index, command)),
        );
        self.loaded = Some(loaded);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held() -> DeckState {
        DeckState {
            loaded: true,
            playing: true,
            position_s: 61.5,
            cue_s: 4.0,
            tempo: 1.04,
            keylock: true,
            key_adjust: 2.0,
            loop_start_s: Some(10.0),
            loop_end_s: Some(14.0),
            loop_active: true,
            ..DeckState::default()
        }
    }

    #[test]
    fn a_deck_comes_back_where_it_was_and_paused() {
        let commands = restore_commands(&held(), [None; HOTCUES]);
        assert!(matches!(
            commands.last(),
            Some(DeckCommand::Seek { seconds }) if (*seconds - 61.5).abs() < 1e-9
        ));
        assert!(
            !commands
                .iter()
                .any(|c| matches!(c, DeckCommand::Play | DeckCommand::TogglePlay)),
            "nothing starts by itself"
        );
        assert!(
            later_commands(&held())
                .iter()
                .any(|c| matches!(c, DeckCommand::SetTempo(t) if (*t - 1.04).abs() < 1e-9)),
            "the tempo goes after the load settles"
        );
        assert!(
            commands
                .iter()
                .any(|c| matches!(c, DeckCommand::SetKeylock(true)))
        );
        assert!(
            commands
                .iter()
                .any(|c| matches!(c, DeckCommand::SetKeyAdjust(k) if (*k - 2.0).abs() < 1e-6))
        );
        assert!(commands.iter().any(|c| matches!(
            c,
            DeckCommand::SetLoop(Some(LoopRange { start_s, end_s, active: true }))
                if (*start_s - 10.0).abs() < 1e-9 && (*end_s - 14.0).abs() < 1e-9
        )));
        assert!(commands.iter().any(|c| matches!(
            c,
            DeckCommand::RestoreCues { cue_s: Some(c), .. } if (*c - 4.0).abs() < 1e-9
        )));
    }

    #[test]
    fn a_deck_at_the_start_without_a_loop_needs_no_seek_or_loop() {
        let state = DeckState {
            loaded: true,
            tempo: 1.0,
            ..DeckState::default()
        };
        let commands = restore_commands(&state, [None; HOTCUES]);
        assert!(
            !commands
                .iter()
                .any(|c| matches!(c, DeckCommand::Seek { .. } | DeckCommand::SetLoop(_)))
        );
    }

    #[test]
    fn a_position_that_is_not_a_number_is_not_sent() {
        let state = DeckState {
            position_s: f64::NAN,
            cue_s: f64::NAN,
            tempo: 1.0,
            ..DeckState::default()
        };
        let commands = restore_commands(&state, [None; HOTCUES]);
        assert!(
            !commands
                .iter()
                .any(|c| matches!(c, DeckCommand::Seek { .. }))
        );
        assert!(
            commands
                .iter()
                .any(|c| matches!(c, DeckCommand::RestoreCues { cue_s: None, .. }))
        );
    }
}
