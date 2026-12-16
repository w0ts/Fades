//! A recorded set played back: the moves go to the audio thread through a
//! timed lane, fed ahead by the feeder thread, with the set's tracks found
//! by their identity and loaded whole. While it plays, the app's own
//! commands for what the set holds wait (the AUTO mode included), the
//! mixer shows the set's moves, and nothing is added to the play history.
//! When it ends or is stopped, every deck stops and the User's sound
//! settings, mixer and FX are put back.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use fades_engine::journal::{Checkpoint, SetEvent, Stamped};
use fades_engine::takeover::{Mask, key_of};
use fades_engine::{Command, DECKS, DeckCommand, Lane, LaneMarks, SyncCommand};

use super::set_recording::TrackTable;
use crate::set_takes::{self, Take};

use crate::i18n::tr;
use crate::mixer_view::MixerStatus;
use crate::set_feeder::{Feeder, Sources};
use crate::set_file::{self, TrackEntry};
use crate::set_play::{self, Step, Timed};
use crate::{App, deck_view::DeckView};

/// A set playing.
#[derive(Debug)]
pub(crate) struct Playback {
    feeder: Option<Feeder>,
    pub(super) marks: LaneMarks,
    /// The lane, until its first seconds are fed.
    lane: Option<Box<Lane>>,
    /// The steps, to show the set's moves as they play.
    pub(super) steps: Vec<Timed>,
    shown: usize,
    pub(super) title: String,
    pub(super) path: PathBuf,
    length: u64,
    pub(super) rate: u32,
    /// The controls the User took over (shared with the audio thread).
    pub(super) mask: Arc<Mask>,
    /// The set as it plays (the base with its takes): what a control
    /// given back gets again.
    pub(super) moves: Vec<Stamped>,
    pub(super) outside: Vec<Stamped>,
    pub(super) takes: Vec<Take>,
    /// What the User plays over the set, recorded for a take.
    pub(super) overdub: Option<super::set_overdub::Overdub>,
    /// The tracks the User loads over the set, after the set's own.
    pub(super) added: TrackTable,
    recorded: Vec<Checkpoint>,
    played: Vec<Checkpoint>,
    /// The farthest a deck stood from where it stood when recorded (s).
    pub(super) drift: f64,
    tracks: Vec<TrackEntry>,
    /// The set's tracks not found in the library.
    pub(super) missing: usize,
    /// The set's track on each deck now.
    pub(super) on_decks: [Option<usize>; DECKS],
    /// What the User had before the set played.
    user_mixer: MixerStatus,
    user_fx: [crate::fx_view::UnitStatus; fades_engine::FX_UNITS],
    user_routing: [fades_engine::FxRouting; fades_engine::FX_UNITS],
    user_clock_bpm: f64,
    /// The outside clocks the User's sync followed (Link, MIDI clock in).
    user_link: bool,
    user_external: bool,
}

impl App {
    pub(crate) fn set_playing(&self) -> bool {
        self.set.playback.is_some()
    }

    /// Plays the set at `path` from its start.
    pub(crate) fn play_set(&mut self, path: &Path) {
        if self.set_recording() || self.set_saving() {
            crate::toast::warning(tr("A set cannot play while one is recorded."));
            return;
        }
        self.stop_set_playback();
        let set = match set_file::read(path) {
            Ok(set) => set,
            Err(e) => {
                crate::toast::error(format!("{} {e}", tr("Cannot open the set:")));
                return;
            }
        };
        if set.newer || set.unknown > 0 {
            crate::toast::warning(format!(
                "{} {}",
                set.unknown,
                tr("moves this version cannot play")
            ));
        }
        let sources: Vec<Sources> = set
            .header
            .tracks
            .iter()
            .map(|entry| self.set_track_sources(entry))
            .collect();
        let missing = sources.iter().filter(|s| s.track.is_none()).count();
        let (moves, outside) = set_takes::merge(&set.moves, &set.outside, &set.takes);
        let steps = set_play::plan(&moves, &outside);
        self.set.stems_missing = set_play::stems_missing(&steps, |i| {
            sources
                .get(i)
                .is_some_and(|s| s.track.is_some() && s.stems.is_none())
        });
        let rate = set.header.rate;
        let fresh = fades_engine::FreshSound::new(self.output_rate());
        if let Some(first) = set.checkpoints.first() {
            fresh.stagger_from(first.stagger_clock);
        }
        let (writer, marks, lane) = fades_engine::lane(Some(fresh));
        let mask = marks.mask();
        let feeder = match Feeder::start(steps.clone(), sources, rate, writer) {
            Ok(feeder) => feeder,
            Err(e) => {
                crate::toast::error(format!("{} {e}", tr("Cannot open the set:")));
                return;
            }
        };
        // What the User sent before stays before the set, and every deck
        // falls silent: the set starts from silence, as it was recorded.
        self.outbox
            .extend((0..DECKS).map(|d| Command::Deck(d, DeckCommand::Unload)));
        self.flush();
        let user_sync = self.engine_state().sync;
        // The panels start empty: the set loads its own tracks.
        for (i, deck) in self.decks.iter_mut().enumerate() {
            *deck = DeckView::new(i);
            deck.set_zoom(self.settings.wave_zoom_s);
        }
        self.set.opened = Some(path.to_path_buf());
        self.set.playback = Some(Playback {
            feeder: Some(feeder),
            marks,
            lane: Some(lane),
            steps,
            shown: 0,
            title: super::set_recording::file_title(path),
            path: path.to_path_buf(),
            length: set.header.length_frames,
            mask,
            moves,
            outside,
            takes: set.takes,
            overdub: None,
            added: TrackTable::after(set.header.tracks.len()),
            rate,
            recorded: set.checkpoints,
            played: Vec::new(),
            drift: 0.0,
            tracks: set.header.tracks,
            missing,
            on_decks: [None; DECKS],
            user_mixer: self.mixer.status(),
            user_fx: self.fx.status(),
            user_routing: self.fx.routings(),
            user_clock_bpm: user_sync.clock_bpm,
            user_link: user_sync.link,
            user_external: user_sync.external,
        });
        if missing > 0 {
            crate::toast::warning(format!(
                "{missing} {}",
                tr("of the set's tracks are not in the library: their decks stay empty")
            ));
        }
        if self.set.stems_missing > 0 {
            crate::toast::warning(format!(
                "{} {}",
                self.set.stems_missing,
                tr("of the set's tracks played as stems have no stems here: they play whole")
            ));
        }
    }

    /// Where the set's track `entry` is here, found by its identity: its
    /// file and its stems' file.
    fn set_track_sources(&mut self, entry: &TrackEntry) -> Sources {
        let Some(id) = self.find_set_track(entry) else {
            return Sources::default();
        };
        let track = self
            .browser
            .library()
            .and_then(|lib| lib.track(id).ok().flatten())
            .map(|t| PathBuf::from(t.path));
        let stems = super::set_recording::stems_here(&self.browser, id);
        if let (Some(file), Some(used)) = (&stems, &entry.stems) {
            let here = crate::stems::separated_by(file);
            if here != used.separated_by {
                log::info!(
                    "set playback: the stems of {} were separated otherwise than when the set \
                     was recorded: they sound different",
                    entry.title
                );
            }
        }
        Sources { track, stems }
    }

    /// The views that keep their own model show a move of the set's (or
    /// one given back) as if they had made it: the mixer, the FX units,
    /// a deck's tempo fader, loop size and stems' controls.
    pub(super) fn reflect_set_move(&mut self, command: &Command) {
        match command {
            Command::Mixer(m) => self.mixer.reflect(m),
            Command::Fx(f) => {
                self.fx.reflect(f);
                self.mixer.reflect_fx(f);
            }
            Command::Deck(d, _) | Command::Stem(d, _) => {
                if let Some(view) = self.decks.get_mut(*d) {
                    view.reflect(command);
                }
            }
            _ => {}
        }
    }

    /// Deck `deck`'s panel shows the set's track `entry` (none: an empty
    /// deck) as a load of the User's would, found by its identity; the
    /// engine has it from the set already, so nothing is sent. A track the
    /// library does not hold shows the set's name for it. A load of stems
    /// shows the stems' lanes, when they are here.
    fn show_set_track(&mut self, deck: usize, entry: Option<&TrackEntry>, stems: bool) {
        let Some(entry) = entry else {
            self.decks[deck].show_empty();
            return;
        };
        let found = self
            .find_set_track(entry)
            .and_then(|id| self.library_request(id));
        if let Some((id, mut request)) = found {
            request.output_rate = self.output_rate();
            request.shows_only = true;
            request.stems = stems
                .then(|| super::set_recording::stems_here(&self.browser, id))
                .flatten();
            self.decks[deck].show_empty();
            self.decks[deck].load(request);
        } else {
            let row = fades_library::TrackRow {
                title: entry.title.clone(),
                artist: entry.artist.clone(),
                ..fades_library::TrackRow::default()
            };
            let mut request = crate::track_store::load_request(&row, &[], false);
            // No library track behind it.
            request.track_id = None;
            self.decks[deck].show_absent(request, entry.length_s);
        }
    }

    /// Each frame: the lane goes in once fed, the mixer follows the set,
    /// the decks are compared with the recording, and the set ends.
    pub(crate) fn poll_set_playback(&mut self) {
        self.poll_closing_take();
        let Some(playback) = &mut self.set.playback else {
            return;
        };
        playback.marks.free_skipped();
        let silent = !self.engine_state().decks[..DECKS].iter().any(|d| d.loaded);
        let Some(playback) = &mut self.set.playback else {
            return;
        };
        if playback.lane.is_some() && silent && playback.feeder.as_ref().is_some_and(Feeder::primed)
        {
            let lane = playback.lane.take();
            if let Ok(engine) = &mut self.engine {
                // The User's gestures take what they move from here.
                let sender = engine.controller().command_sender();
                sender.set_takeover(Some(Arc::clone(&playback.mask)));
                match sender.send(Command::Lane(lane)) {
                    // The queue is full: it goes in on a later frame.
                    Err(Command::Lane(lane)) => playback.lane = lane,
                    Err(_) => {}
                    Ok(()) => {
                        playback.overdub =
                            super::set_overdub::Overdub::start(&sender, &playback.path);
                    }
                }
            }
        }
        let played = playback.marks.played();
        let started = playback.marks.started();
        // What the views show, in the order the engine applied it.
        let mut shown = Vec::new();
        while let Some(t) = playback.steps.get(playback.shown) {
            if !started || t.frame > played {
                break;
            }
            match &t.step {
                Step::Event(e) => {
                    // A control taken over shows the User's hand.
                    if let Some(c) = reflected(e, playback.rate)
                        && !key_of(&c).is_some_and(|k| playback.mask.taken(k))
                    {
                        shown.push(Shown::Move(c));
                    }
                }
                Step::Load { deck, index, stems } => {
                    playback.on_decks[*deck] = Some(*index);
                    shown.push(Shown::Track(
                        *deck,
                        playback.tracks.get(*index).cloned(),
                        *stems,
                    ));
                }
                Step::Unload(deck) => {
                    playback.on_decks[*deck] = None;
                    shown.push(Shown::Track(*deck, None, false));
                }
                // The panel keeps the track: the stems' lanes are not drawn.
                Step::Grow { .. } | Step::Ungrow(_) => {}
            }
            playback.shown += 1;
        }
        let mut fresh = Vec::new();
        playback.marks.drain(&mut fresh);
        for mark in &fresh {
            if let Some(d) = set_play::drift(&playback.recorded, mark) {
                playback.drift = playback.drift.max(d);
            }
        }
        playback.played.extend(fresh);
        let ended = started && played >= playback.length;
        for s in shown {
            match s {
                Shown::Move(c) => self.reflect_set_move(&c),
                Shown::Track(deck, entry, stems) => {
                    self.show_set_track(deck, entry.as_ref(), stems);
                }
            }
        }
        if ended {
            self.stop_set_playback();
        }
    }

    /// Ends the playback: the lane comes off, every deck stops, and what
    /// the User had is put back.
    pub(crate) fn stop_set_playback(&mut self) {
        let Some(mut playback) = self.set.playback.take() else {
            return;
        };
        if let Ok(engine) = &mut self.engine {
            engine.controller().command_sender().set_takeover(None);
        }
        self.close_overdub(&mut playback);
        let fed = playback.feeder.take().map_or_default(Feeder::finish);
        let mut back: Vec<Command> = vec![Command::Lane(None)];
        back.extend((0..DECKS).map(|d| Command::Deck(d, DeckCommand::Pause)));
        self.mixer.restore(&playback.user_mixer);
        self.fx.restore(&playback.user_fx, &mut back);
        self.fx.restore_routings(playback.user_routing);
        back.extend(self.sound_commands(playback.user_clock_bpm));
        back.extend([
            Command::Sync(SyncCommand::SetLink(playback.user_link)),
            Command::Sync(SyncCommand::SetExternal(playback.user_external)),
        ]);
        self.outbox.extend(back);
        if let Ok(engine) = &mut self.engine {
            engine.controller().forget_keylocks();
        }
        self.send_keylock();
        if playback.drift > set_play::DRIFT_TOLERANCE_S {
            log::warn!(
                "set playback of {}: the decks strayed up to {:.3} s from the recording",
                playback.title,
                playback.drift
            );
        }
        let missing = fed.missing.len().max(playback.missing);
        log::info!(
            "set playback of {} ended: {} checkpoints compared, {missing} tracks missing",
            playback.title,
            playback.played.len()
        );
    }

    /// The playback's text: the set's name and where it stands.
    pub(super) fn set_playback_text(&self) -> Option<([String; 2], String)> {
        let p = self.set.playback.as_ref()?;
        let rate = f64::from(p.rate.max(1));
        let played = p.marks.played() as f64 / rate;
        let length = p.length as f64 / rate;
        let label = |played: &str| {
            let length = super::recording::clock_text(length);
            format!("■ {} {played} / {length}", p.title)
        };
        let labels = [
            label(&super::recording::clock_text(played)),
            label(super::recording::WIDEST_CLOCK),
        ];
        let mut hint = vec![tr("Stop the set's playback").to_owned()];
        for (d, on) in p.on_decks.iter().enumerate() {
            if let Some(entry) = on.and_then(|i| p.tracks.get(i)) {
                hint.push(format!(
                    "{}: {} - {}",
                    deck_letter(d),
                    entry.artist,
                    entry.title
                ));
            }
        }
        if p.missing > 0 {
            hint.push(format!("{} {}", p.missing, tr("tracks missing")));
        }
        if p.drift > set_play::DRIFT_TOLERANCE_S {
            hint.push(format!(
                "{} {:.0} ms",
                tr("Strays from the recording by"),
                p.drift * 1000.0
            ));
        }
        Some((labels, hint.join("\n")))
    }

    /// Whether the playback fed every move due by `frame` (tests).
    #[cfg(test)]
    pub(crate) fn set_playback_fed(&self, frame: u64) -> bool {
        self.set.playback.as_ref().is_none_or(|p| {
            p.lane.is_none() && p.feeder.as_ref().is_none_or(|f| f.ready_through(frame))
        })
    }

    /// The set's stems tracks playing whole for want of their stems (tests).
    #[cfg(test)]
    pub(crate) fn set_stems_missing(&self) -> Option<usize> {
        self.set.opened.as_ref().map(|_| self.set.stems_missing)
    }

    /// Frames played of the set (tests).
    #[cfg(test)]
    pub(crate) fn set_played(&self) -> Option<u64> {
        let p = self.set.playback.as_ref()?;
        p.marks.started().then(|| p.marks.played())
    }
}

/// What a view shows of the playback.
enum Shown {
    Move(Command),
    /// A deck's track, and whether as stems.
    Track(usize, Option<TrackEntry>, bool),
}

/// The command of a set's move that a view shows, as the engine got it;
/// the moves no view keeps a model of are left out (nothing is built
/// for them).
fn reflected(event: &SetEvent, rate: u32) -> Option<Command> {
    match event {
        SetEvent::Mixer(c) => Some(Command::Mixer(*c)),
        SetEvent::Fx(_) | SetEvent::Deck(..) | SetEvent::Stem(..) => {
            fades_engine::journal::replay::command(event, rate)
        }
        _ => None,
    }
}

fn deck_letter(deck: usize) -> char {
    char::from(b'A' + u8::try_from(deck).unwrap_or(0))
}
