//! Set recording in the app: SET (beside REC, which it never starts)
//! records every move that changes the sound to `<Recordings>/Sets/`, as
//! a part file while it runs (`set_file`) and a `.fset` once stopped. A
//! part a crash left behind is offered back at the next start.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use eframe::egui::{self, Ui};
use fades_engine::journal::{self, MaterialKind, Origin, SetEvent, Stamped, codec};
use fades_engine::timecode::DeckTimecode;
use fades_engine::{
    Command, DECKS, DeckCommand, EngineState, KeylockRange, LoopRange, MixerCommand, SyncCommand,
};

use super::track_list::{TrackKey, named_entry};
use crate::browser::Browser;
use crate::deck_view::DeckView;
use crate::i18n::tr;
use crate::modal::{self, Ask};
use crate::set_file::{self, SetHeader, TrackEntry, TrackRecord};
use crate::toolkit::{Button, Icon};
use crate::{App, theme, widgets};

/// Set recording's part of the app.
#[derive(Debug, Default)]
pub(crate) struct SetState {
    pub(super) recording: Option<Recording>,
    /// The tracks the running recording loads, and the note the loads of
    /// each carry (its number in the set, plus one).
    tracks: TrackTable,
    /// A part file a crash left, and the question about it.
    recover: Option<(Ask<Recover>, PathBuf)>,
    /// The set open for playback.
    pub(crate) opened: Option<PathBuf>,
    /// Its tracks played as stems whose stems are not on this machine
    /// (they play whole).
    pub(super) stems_missing: usize,
    /// A set to delete, once the User says so.
    delete: Option<(Ask<()>, PathBuf)>,
    /// A set to play, once the User says so.
    pub(crate) load: Option<(Ask<()>, PathBuf)>,
    /// Whether the sets folder was looked through for leftovers.
    pub(super) looked_for_parts: bool,
    /// Why the last recording failed or what it saved, for SET's hint.
    pub(crate) last: Option<Result<PathBuf, String>>,
    /// A set playing back.
    pub(super) playback: Option<super::set_playback::Playback>,
    /// A take being written to its set once its recorder let go.
    pub(super) closing: Option<super::set_overdub::Closing>,
    /// The take list is open.
    pub(crate) takes_open: bool,
    /// SET was pressed: the capture runs, and the recording starts once
    /// the audio thread handed over its state as the capture went in.
    starting: Option<Starting>,
    /// SET's question before it starts or stops (and whether it asked to
    /// stop): it always asks.
    pub(crate) ask: Option<(Ask<()>, bool)>,
    /// Where its button was last drawn.
    #[cfg(test)]
    pub(crate) button: Option<egui::Rect>,
}

/// A recording on its way: the capture opened at the press, and what the
/// interface itself held then.
#[derive(Debug)]
struct Starting {
    capture: journal::Capture,
    /// The sound settings, the mixer and the FX as the press found them:
    /// everything the interface sent before the capture, nothing after.
    sound: Vec<Command>,
    pressed: Instant,
}

/// How long SET waits for the audio thread to take its start before it
/// gives up and says so.
const START_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Debug)]
pub(super) struct Recording {
    recorder: journal::Recorder,
    pub(super) part: PathBuf,
    rate: u32,
    pub(super) started: Instant,
    /// A live input played while it ran.
    live: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Recover {
    Keep,
    Delete,
}

/// The tracks a recording loads, each written once to its file.
#[derive(Debug, Default)]
pub(super) struct TrackTable {
    notes: HashMap<TrackKey, u64>,
    /// Entries not written yet.
    fresh: Vec<TrackRecord>,
    /// The set's tracks before these (an overdub adds to a set's).
    first: usize,
}

impl TrackTable {
    /// A table for the tracks loaded over a set that has `first` already.
    pub(super) fn after(first: usize) -> Self {
        Self {
            first,
            ..Self::default()
        }
    }

    /// The entries added, in the set's order (an overdub's new tracks).
    pub(super) fn added(&self) -> Vec<TrackEntry> {
        let mut added = self.fresh.clone();
        added.sort_by_key(|r| r.index);
        added.into_iter().map(|r| r.entry).collect()
    }

    /// The note of the track `key`, a new entry made by `entry` the first
    /// time.
    fn note(&mut self, key: TrackKey, entry: impl FnOnce() -> TrackEntry) -> u64 {
        if let Some(&note) = self.notes.get(&key) {
            return note;
        }
        let index = self.first + self.notes.len();
        let note = index as u64 + 1;
        self.notes.insert(key, note);
        self.fresh.push(TrackRecord {
            index,
            entry: entry(),
        });
        note
    }

    /// The note of the track loaded on `deck`, or 0 without one.
    pub(super) fn note_deck(&mut self, deck: &DeckView, browser: &mut Browser) -> u64 {
        let Some(key) = TrackKey::on(deck) else {
            return 0;
        };
        let library = match key {
            TrackKey::Library(id) => Some(id),
            TrackKey::Elsewhere(_) => None,
        };
        self.note(key, || match library {
            Some(id) => track_entry(browser, id),
            None => named_entry(deck),
        })
    }

    fn take_fresh(&mut self) -> impl Iterator<Item = Vec<u8>> {
        std::mem::take(&mut self.fresh)
            .into_iter()
            .filter_map(|r| serde_json::to_vec(&r).ok())
    }
}

/// Whether `command` gives a player deck a new track.
pub(crate) fn load_deck(command: &Command) -> Option<usize> {
    match command {
        Command::Deck(d, _) if *d < DECKS => match journal::project(command) {
            Some(SetEvent::Material(_, kind)) if set_file::starts_track(kind) => Some(*d),
            _ => None,
        },
        _ => None,
    }
}

impl App {
    /// Where sets are kept.
    pub(crate) fn sets_dir(&self) -> PathBuf {
        crate::storage::folders::sets(&self.settings)
    }

    /// A recording runs (and was not asked to stop).
    pub(crate) fn set_recording(&self) -> bool {
        self.set.starting.is_some()
            || self
                .set
                .recording
                .as_ref()
                .is_some_and(|r| !r.recorder.stopping())
    }

    /// A stop was asked for and the set is not written yet.
    pub(crate) fn set_saving(&self) -> bool {
        self.set
            .recording
            .as_ref()
            .is_some_and(|r| r.recorder.stopping())
    }

    /// Seconds recorded so far.
    pub(crate) fn set_seconds(&self) -> f64 {
        self.set.recording.as_ref().map_or(0.0, |r| {
            let frames = r.recorder.frames();
            if frames == 0 || r.rate == 0 {
                r.started.elapsed().as_secs_f64()
            } else {
                frames as f64 / f64::from(r.rate)
            }
        })
    }

    /// What SET asks for: a question first, always; the recording starts
    /// or stops once it is answered (`set_prompt`).
    pub(crate) fn request_set_toggle(&mut self) {
        if self.set_saving() {
            return;
        }
        let stopping = self.set_recording();
        let seconds = stopping.then(|| self.set_seconds());
        let texts = ("Start recording the set?", "Stop recording the set?");
        let ask = super::recording::record_ask("Set recording", texts, seconds);
        self.set.ask = Some((ask, stopping));
    }

    pub(crate) fn toggle_set_recording(&mut self) {
        if self.set_saving() {
            return;
        }
        if self.set.starting.is_some() {
            self.cancel_set_start();
        } else if self.set.recording.is_some() {
            self.stop_set_recording();
        } else {
            self.begin_set_recording();
        }
    }

    /// Opens the capture at once: every command after it is the set's.
    /// What the set starts from is the audio thread's state as the capture
    /// went in (`poll_set_start`), so no command falls between the two,
    /// however busy the queue.
    fn begin_set_recording(&mut self) {
        if let Err(away) = crate::storage::folders::ready(&self.settings) {
            return self.set_failed(away);
        }
        // What waits goes out first: it belongs to before the set.
        self.flush();
        // The clock's tempo is the engine's: put in at the start.
        let sound = self.sound_commands(0.0);
        let Ok(engine) = &mut self.engine else {
            return;
        };
        let sender = engine.controller().command_sender();
        match journal::Capture::start_with(&sender, Some(Command::Reseed(seed_now()))) {
            Ok(capture) => {
                self.set.tracks = TrackTable::default();
                self.set.starting = Some(Starting {
                    capture,
                    sound,
                    pressed: Instant::now(),
                });
                self.poll_set_start();
            }
            Err(e) => self.set_failed(format!("{} {e}", tr("Cannot record the set:"))),
        }
    }

    /// Starts the recording once the audio thread handed over its state;
    /// gives up after `START_WAIT`.
    fn poll_set_start(&mut self) {
        let Some(starting) = &mut self.set.starting else {
            return;
        };
        if let Some(state) = starting.capture.start_state() {
            if let Some(starting) = self.set.starting.take() {
                self.start_set_recording(starting, &state);
            }
            return;
        }
        if starting.pressed.elapsed() < START_WAIT {
            return;
        }
        let applied = self.engine_state().applied;
        let sent = self
            .engine
            .as_mut()
            .map_or(0, |e| e.controller().command_sender().sent());
        log::warn!(
            "set recording: the audio engine did not take the start in {} s (sent {sent}, applied {applied})",
            START_WAIT.as_secs()
        );
        self.cancel_set_start();
        self.set_failed(tr("Cannot record the set: the audio engine does not answer").to_owned());
    }

    /// Closes a capture that never became a recording.
    fn cancel_set_start(&mut self) {
        if self.set.starting.take().is_none() {
            return;
        }
        if let Ok(engine) = &mut self.engine
            && let Err(e) = journal::Capture::close(&engine.controller().command_sender())
        {
            log::warn!("set recording: the capture is not closed: {e}");
        }
    }

    fn set_failed(&mut self, why: String) {
        log::warn!("set recording: {why}");
        crate::toast::error(why.clone());
        self.set.last = Some(Err(why));
    }

    fn start_set_recording(&mut self, starting: Starting, state: &EngineState) {
        let Ok(engine) = &mut self.engine else {
            return;
        };
        let info = engine.info();
        let (rate, block) = (info.sample_rate, info.buffer_frames.unwrap_or(0));
        let sender = engine.controller().command_sender();
        let dir = self.sets_dir();
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.set_failed(format!("{} {e}", tr("Cannot record the set:")));
            return;
        }
        let name = set_file::name_at(fades_library::clock::LocalTime::now());
        let part = set_file::free_path(&dir, &name);
        let header = SetHeader {
            title: name.clone(),
            made: name.trim_start_matches("Set ").to_owned(),
            rate,
            block,
            ..SetHeader::default()
        };
        let mut bytes = Vec::new();
        if let Ok(json) = serde_json::to_vec(&header) {
            codec::put_record(&mut bytes, codec::HEADER, &json);
        }
        let snapshot = self.set_snapshot(starting.sound, state);
        for record in self.set.tracks.take_fresh() {
            codec::put_record(&mut bytes, codec::TRACK, &record);
        }
        let mut moves = codec::MoveWriter::default();
        for (event, note) in snapshot {
            let m = Stamped {
                frame: 0,
                seq: 0,
                origin: Origin::Snapshot,
                event,
                note,
            };
            moves.put(&mut bytes, &m);
        }
        let file = std::fs::File::create(&part).and_then(|mut f| {
            f.write_all(&bytes)?;
            Ok(f)
        });
        let file = match file {
            Ok(f) => f,
            Err(e) => {
                if let Err(e) = journal::Capture::close(&sender) {
                    log::warn!("set recording: the capture is not closed: {e}");
                }
                self.set_failed(format!("{} {e}", tr("Cannot record the set:")));
                return;
            }
        };
        let sink = Box::new(std::io::BufWriter::new(file));
        match journal::Recorder::with_capture(&sender, starting.capture, sink) {
            Ok(recorder) => {
                log::info!("set recording: {}", part.display());
                self.set.recording = Some(Recording {
                    recorder,
                    part,
                    rate,
                    started: Instant::now(),
                    live: false,
                });
                self.set.last = None;
            }
            Err(e) => {
                drop(std::fs::remove_file(&part));
                self.set_failed(format!("{} {e}", tr("Cannot record the set:")));
            }
        }
    }

    /// Asks the recording to stop; the set is written once the audio
    /// thread let go of it (`poll_set_recording`).
    pub(crate) fn stop_set_recording(&mut self) {
        // The moves still waiting belong to the set.
        self.flush();
        let live = self.live_inputs_used();
        let Some(recording) = &mut self.set.recording else {
            return;
        };
        recording.live |= live;
        if let Err(e) = recording.recorder.request_stop() {
            crate::toast::warning(format!("{} {e}", tr("The set recording goes on:")));
        }
    }

    /// Writes the set once a stop asked for went through.
    pub(crate) fn poll_set_recording(&mut self) {
        self.poll_set_start();
        let live = self.live_inputs_used();
        let Some(recording) = &mut self.set.recording else {
            return;
        };
        recording.live |= live;
        if !recording.recorder.finished() {
            return;
        }
        let Some(Recording {
            recorder,
            part,
            live,
            ..
        }) = self.set.recording.take()
        else {
            return;
        };
        let recorded = recorder.join();
        let finished = set_file::finish_part(&part, |h| {
            h.length_frames = h.length_frames.max(recorded.frames);
            h.flags.dropped = recorded.dropped;
            h.flags.damaged =
                recorded.dropped > 0 || recorded.cut_short || recorded.write_error.is_some();
            h.flags.live_inputs |= live;
        });
        match finished {
            Ok(path) => {
                let name = file_title(&path);
                crate::toast::info(format!("{} {name}", tr("Set recording stopped: saved as")));
                if live {
                    crate::toast::warning(tr(
                        "This set used a live input: it is not in the recording",
                    ));
                }
                self.set.last = Some(Ok(path));
            }
            Err(e) => self.set_failed(format!("{} {e}", tr("Cannot save the set:"))),
        }
        self.refresh_set_listing();
    }

    /// Whether a deck plays a live input now.
    fn live_inputs_used(&self) -> bool {
        self.decks.iter().any(|d| d.live)
    }

    /// The note a load sent to `deck` carries: the set's number for the
    /// track the deck shows (written to the set the first time). A guest's
    /// track and a file outside the library are in the set by their names
    /// alone: the set says what played, and that it is missing.
    pub(crate) fn set_note_for_load(&mut self, deck: usize) -> u64 {
        if self.set.playback.is_some() {
            return self.overdub_note_for_load(deck);
        }
        if self.set.recording.is_none() && self.set.starting.is_none() {
            return 0;
        }
        let Some(deck) = self.decks.get(deck) else {
            return 0;
        };
        let note = self.set.tracks.note_deck(deck, &mut self.browser);
        // While the recording starts, its new tracks go in with its start.
        if let Some(recording) = &self.set.recording {
            for record in self.set.tracks.take_fresh() {
                recording.recorder.side(codec::TRACK, record);
            }
        }
        note
    }

    /// The sound settings, the mixer and the FX as commands: what a set
    /// starts from, and what is put back after one played.
    pub(super) fn sound_commands(&mut self, clock_bpm: f64) -> Vec<Command> {
        let s = &self.settings;
        let mut commands: Vec<Command> = [
            MixerCommand::FilterModel(s.filter_model),
            MixerCommand::FilterResonance(s.filter_resonance),
            MixerCommand::MasterMono(s.master_mono),
            MixerCommand::MonitorMono(s.monitor_mono),
            MixerCommand::Headroom(s.headroom_db()),
            MixerCommand::EqModel(s.eq_model),
            MixerCommand::LimiterModel(s.limiter_model),
        ]
        .map(Command::Mixer)
        .into();
        commands.extend([
            Command::Sync(SyncCommand::SetAutoMaster(s.auto_master)),
            Command::Sync(SyncCommand::SetOnAirOnly(s.on_air_master)),
            Command::Sync(SyncCommand::SetSampleDecksLead(s.sample_decks_master)),
            Command::Sync(SyncCommand::SetOwnTempoStart(s.own_tempo_start)),
            Command::Sync(SyncCommand::SetClockBpm(clock_bpm)),
        ]);
        commands.extend(self.mixer.all_commands());
        commands.extend(self.fx.all_commands());
        commands
    }

    /// The state at the set's start, as moves: the sound settings, the
    /// mixer, the FX (`sound`, as the press found them), the decks'
    /// settings, each loaded deck's track (by identity) with its grid,
    /// cues, tempo, key and loop, from the engine's `state` as the capture
    /// went in. Where the decks stand comes from the audio thread's first
    /// checkpoint (`set_file`).
    fn set_snapshot(&mut self, sound: Vec<Command>, state: &EngineState) -> Vec<(SetEvent, u64)> {
        let mut commands: Vec<Command> = sound
            .into_iter()
            .map(|c| match c {
                Command::Sync(SyncCommand::SetClockBpm(_)) => {
                    Command::Sync(SyncCommand::SetClockBpm(state.sync.clock_bpm))
                }
                c => c,
            })
            .collect();
        let s = &self.settings;
        let range = if s.keylock_scratch_range {
            KeylockRange::Scratch
        } else {
            KeylockRange::Normal
        };
        let mut out: Vec<(SetEvent, u64)> = Vec::new();
        let put = |out: &mut Vec<_>, commands: &mut Vec<Command>| {
            out.extend(
                commands
                    .drain(..)
                    .filter_map(|c| journal::project(&c))
                    .map(|e| (e, 0)),
            );
        };
        put(&mut out, &mut commands);
        // The outside clocks the sync follows (their readings are the
        // set's own, block by block).
        out.push((SetEvent::Sync(SyncCommand::SetLink(state.sync.link)), 0));
        out.push((
            SetEvent::Sync(SyncCommand::SetExternal(state.sync.external)),
            0,
        ));
        for d in 0..DECKS {
            let deck = state.decks[d];
            out.push((SetEvent::Keylock(d, deck.keylock_engine), 0));
            if state.timecode[d].is_some() {
                // A record drives the deck: its drives follow, block by block.
                out.push((SetEvent::Timecode(d, Some(DeckTimecode::default())), 0));
            }
            let note = if deck.loaded {
                let tracks = &mut self.set.tracks;
                tracks.note_deck(&self.decks[d], &mut self.browser)
            } else {
                0
            };
            if note > 0 {
                let kind = if deck.stems {
                    MaterialKind::LoadStems
                } else {
                    MaterialKind::Load
                };
                out.push((SetEvent::Material(d, kind), note));
                let grid = self.decks[d].grid(&deck).cloned();
                commands.push(Command::Deck(d, DeckCommand::SetGrid(grid)));
                commands.push(Command::Deck(
                    d,
                    DeckCommand::RestoreCues {
                        cue_s: Some(deck.cue_s),
                        hotcues: deck.hotcues,
                    },
                ));
                if let (Some(start_s), Some(end_s)) = (deck.loop_start_s, deck.loop_end_s) {
                    commands.push(Command::Deck(
                        d,
                        DeckCommand::SetLoop(Some(LoopRange {
                            start_s,
                            end_s,
                            active: deck.loop_active,
                        })),
                    ));
                }
                self.decks[d].resend_stem_controls(&mut commands);
            }
            for c in [
                DeckCommand::SetSnap(self.settings.snap),
                DeckCommand::SetQuantize(self.settings.quantize),
                DeckCommand::SetKeylockRange(range),
                DeckCommand::SetTempo(deck.tempo),
                DeckCommand::SetKeylock(deck.keylock),
                DeckCommand::SetKeyAdjust(deck.key_adjust),
                DeckCommand::SetSlip(deck.slip),
                DeckCommand::Reverse(deck.reverse),
            ] {
                commands.push(Command::Deck(d, c));
            }
            commands.push(Command::Sync(SyncCommand::SetSync(d, state.sync.synced[d])));
            put(&mut out, &mut commands);
        }
        if !state.sync.auto {
            out.push((SetEvent::Sync(SyncCommand::SetMaster(state.sync.master)), 0));
        }
        out
    }

    /// The set's moves icon with the time recorded, beside REC. A failed recording shows
    /// the warning sign and why on hover.
    pub(crate) fn set_button(&mut self, ui: &mut Ui, t: &theme::Theme, small: bool) {
        use super::recording::{WIDEST_CLOCK, clock_text};
        if let Some(([label, widest], hint)) = self.set_playback_text() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(250));
            let label = if small {
                ["■"; 2]
            } else {
                [&*label, &*widest]
            };
            if widgets::toggle_steady(ui, label.into(), true, t.mix)
                .on_hover_text(hint)
                .clicked()
            {
                self.stop_set_playback();
            }
            // What the User plays over the set: the take's time, and the
            // take list (give back, mute, delete).
            let take = self.take_seconds();
            let label = match take {
                Some(_) if small => String::new(),
                Some(s) => format!("{} {}", tr("TAKE"), clock_text(s)),
                None => tr("TAKES").to_owned(),
            };
            let widest = match take {
                Some(_) if !small => format!("{} {WIDEST_CLOCK}", tr("TAKE")),
                _ => label.clone(),
            };
            let icon = take.map(|_| Icon::Moves);
            if set_toggle(ui, icon, (&label, &widest), (take.is_some(), t.mix))
                .on_hover_text(tr("Takes: what is played over the set, and give back"))
                .clicked()
            {
                self.set.takes_open = !self.set.takes_open;
            }
            return;
        }
        let saving = self.set_saving();
        let recording = self.set_recording() || saving;
        if recording {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(250));
        }
        let failed = matches!(self.set.last, Some(Err(_)));
        let hint = match &self.set.last {
            _ if saving => tr("Saving the set...").to_owned(),
            Some(Err(why)) if !recording => why.clone(),
            _ => tr("Record the set's moves").to_owned(),
        };
        let warn = failed && !recording;
        let time = clock_text(self.set_seconds());
        let [label, widest] = [&*time, WIDEST_CLOCK].map(|time| match (small, warn) {
            (true, true) => "⚠".to_owned(),
            (true, false) => String::new(),
            (false, true) => format!("⚠ {time}"),
            (false, false) => time.to_owned(),
        });
        let icon = (!warn).then_some(Icon::Moves);
        let button = set_toggle(ui, icon, (&label, &widest), (recording, t.mix));
        #[cfg(test)]
        {
            self.set.button = Some(button.rect);
        }
        if button.on_hover_text(hint).clicked() {
            self.request_set_toggle();
        }
    }

    /// At the first frame, a part a crash left in the sets folder is
    /// offered back, one at a time.
    pub(crate) fn set_prompt(&mut self, ctx: &egui::Context) {
        if !self.set.looked_for_parts {
            self.set.looked_for_parts = true;
            self.ask_next_part();
            self.refresh_set_listing();
        }
        let running = self.set_recording();
        if super::recording::show_record_ask(ctx, &mut self.set.ask, running) {
            self.toggle_set_recording();
        }
        if let Some(path) = confirmed(ctx, &mut self.set.delete) {
            self.browser.trash_file(path);
        }
        if self.browser.take_files_moved() {
            self.refresh_set_listing();
        }
        if let Some(path) = confirmed(ctx, &mut self.set.load) {
            self.play_set(&path);
        }
        let Some((ask, part)) = self.set.recover.take() else {
            return;
        };
        let mut slot = Some(ask);
        match modal::show(ctx, &mut slot) {
            Some(answer) => {
                self.recover_part(&part, answer);
                self.ask_next_part();
            }
            None => {
                if let Some(ask) = slot {
                    self.set.recover = Some((ask, part));
                } else {
                    // Later: it stays where it is, asked at the next start.
                    log::info!("set recording: {} kept for later", part.display());
                }
            }
        }
    }

    /// Asks before a recorded set plays: it empties the decks. Where none
    /// can play, says why at once.
    pub(crate) fn ask_play_set(&mut self, path: PathBuf) {
        if self.set_recording() || self.set_saving() {
            self.play_set(&path);
            return;
        }
        let text = format!(
            "{} {}? {}",
            tr("Load"),
            file_title(&path),
            tr("It empties the decks and stops what plays.")
        );
        let ask = Ask::new("Load Set", text)
            .cancel("Cancel")
            .button("Load", ());
        self.set.load = Some((ask, path));
    }

    /// Asks before deleting a recorded set.
    pub(crate) fn ask_delete_set(&mut self, path: PathBuf) {
        let ask = Ask::destructive(
            "Delete",
            format!(
                "{} {}? {}",
                tr("Delete the set"),
                file_title(&path),
                tr("It goes to the Trash.")
            ),
            "Delete",
            (),
        );
        self.set.delete = Some((ask, path));
    }

    /// The sets folder read again for the tree's Sets.
    pub(crate) fn refresh_set_listing(&mut self) {
        let read: Vec<(PathBuf, SetHeader)> = crate::storage::folders::all_sets(&self.settings)
            .iter()
            .flat_map(|dir| set_file::sets_in(dir))
            .filter_map(|path| {
                let header = set_file::read_header(&path)
                    .map_err(|e| log::warn!("set file {}: {e}", path.display()))
                    .ok()?;
                Some((path, header))
            })
            .collect();
        let listing = read
            .into_iter()
            .map(|(path, header)| {
                let missing = header
                    .tracks
                    .iter()
                    .filter(|t| self.find_set_track(t).is_none())
                    .count();
                crate::browser::SetListing {
                    title: header.title.clone(),
                    length_s: header.length_s(),
                    tracks: header.tracks.len(),
                    missing,
                    path,
                }
            })
            .collect();
        self.browser.set_performance_sets(listing);
    }

    /// The library's track for a set's entry, by its identity.
    pub(crate) fn find_set_track(&mut self, entry: &TrackEntry) -> Option<i64> {
        let uid = entry.uid.as_deref()?;
        self.browser.library()?.track_by_uid(uid).ok().flatten()
    }

    fn ask_next_part(&mut self) {
        let running = self.set.recording.as_ref().map(|r| r.part.clone());
        let next = crate::storage::folders::all_sets(&self.settings)
            .iter()
            .flat_map(|dir| set_file::leftover_parts(dir))
            .find(|p| Some(p) != running.as_ref());
        let Some(part) = next else {
            return;
        };
        let ask = Ask::new(
            "Set recording",
            format!(
                "{} ({})",
                tr("A set recording was cut short. Keep it, or move it to the Trash?"),
                file_title(&part)
            ),
        )
        .cancel("Later")
        .danger("Delete", Recover::Delete)
        .button("Keep", Recover::Keep);
        self.set.recover = Some((ask, part));
    }

    pub(super) fn recover_part(&mut self, part: &Path, answer: Recover) {
        match answer {
            Recover::Keep => match set_file::finish_part(part, |h| {
                h.flags.recovered = true;
                h.flags.damaged = true;
            }) {
                Ok(path) => {
                    crate::toast::info(format!(
                        "{} {}",
                        tr("Set recording stopped: saved as"),
                        file_title(&path)
                    ));
                    self.set.last = Some(Ok(path));
                    self.refresh_set_listing();
                }
                Err(e) => self.set_failed(format!("{} {e}", tr("Cannot save the set:"))),
            },
            Recover::Delete => self.browser.trash_file(part.to_owned()),
        }
    }
}

/// Shows the question about a set's file; the file once it was answered
/// yes.
fn confirmed(ctx: &egui::Context, asking: &mut Option<(Ask<()>, PathBuf)>) -> Option<PathBuf> {
    let (ask, path) = asking.take()?;
    let mut slot = Some(ask);
    if modal::show(ctx, &mut slot).is_some() {
        return Some(path);
    }
    *asking = slot.map(|ask| (ask, path));
    None
}

/// A button of SET's: the moves icon, or none, and a text with room for
/// the `widest` it will show; the last of a touch column's small buttons, it takes what its row has left.
fn set_toggle(
    ui: &mut Ui,
    icon: Option<Icon>,
    (label, widest): (&str, &str),
    (on, color): (bool, egui::Color32),
) -> egui::Response {
    let button = match icon {
        Some(icon) => Button::icon_text(icon, label),
        None => Button::new(label),
    };
    // As tall as the bar's other toggles (`widgets::toggle`).
    let text_size = crate::toolkit::button::TEXT_SIZE;
    let wide = if icon.is_some() && !label.is_empty() {
        crate::toolkit::button::icon_text_width(ui, widest, text_size)
    } else {
        crate::toolkit::button::width(ui, widest, text_size)
    };
    let button = button
        .steady(widest)
        .lit(on)
        .color(color)
        .size(egui::vec2(wide, widgets::TOGGLE_HEIGHT));
    crate::toolkit::button::fill_row(ui, |ui| ui.add(button))
}

/// A track's entry in a set: its identity and what shows it when missing.
fn track_entry(browser: &mut Browser, id: i64) -> TrackEntry {
    let row = browser.library_track(id);
    let uid = browser
        .library()
        .and_then(|lib| lib.track_uid(id).ok().flatten());
    TrackEntry {
        uid,
        title: row.as_ref().map_or_default(|r| r.title.clone()),
        artist: row.as_ref().map_or_default(|r| r.artist.clone()),
        length_s: row.and_then(|r| r.duration_s).unwrap_or(0.0),
        stems: stems_here(browser, id).map(|file| set_file::StemsUsed {
            separated_by: crate::stems::separated_by(&file),
        }),
    }
}

/// The stems' file of library track `id` on this machine, if it has one.
pub(super) fn stems_here(browser: &Browser, id: i64) -> Option<PathBuf> {
    browser.stems_path(id).filter(|file| file.is_file())
}

/// A set's name from its file.
pub(crate) fn file_title(path: &Path) -> String {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned());
    let stem = stem.unwrap_or_default();
    stem.trim_end_matches(".fset").to_owned()
}

/// A seed for the noise, different each recording.
fn seed_now() -> u32 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.subsec_nanos());
    nanos | 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_track_is_written_once_and_keeps_its_note() {
        let mut table = TrackTable::default();
        let a = table.note(TrackKey::Library(7), TrackEntry::default);
        let b = table.note(TrackKey::Elsewhere("/k/b.wav".into()), TrackEntry::default);
        assert_eq!((a, b), (1, 2));
        assert_eq!(table.take_fresh().count(), 2);
        assert_eq!(table.note(TrackKey::Library(7), || unreachable!()), 1);
        assert_eq!(table.take_fresh().count(), 0);
    }

    #[test]
    fn only_a_new_track_on_a_player_deck_is_a_load() {
        let track = std::sync::Arc::new(fades_engine::Track::from_stereo(8_000, vec![0.0; 16]));
        let load = Command::Deck(2, DeckCommand::Load(std::sync::Arc::clone(&track)));
        assert_eq!(load_deck(&load), Some(2));
        let editor = Command::Deck(fades_engine::EDITOR, DeckCommand::Load(track));
        assert_eq!(load_deck(&editor), None);
        assert_eq!(load_deck(&Command::Deck(0, DeckCommand::Play)), None);
        assert_eq!(load_deck(&Command::Deck(0, DeckCommand::Ungrow)), None);
    }
}
