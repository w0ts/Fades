use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui;
use fades_control::{Action, MoveMode, Trigger};
use fades_engine::{Command, DECKS, DeckCommand, DeckState, EngineState, Grid, SyncCommand};

use crate::browser::BrowserAction;
use crate::controls::Controls;
use crate::stems::LoadAs;
use crate::{App, is_audio, jog, screen, waveform};

const SCREEN_PERIOD: Duration = Duration::from_millis(33);

const SEARCH_SECONDS_PER_TURN: f64 = 80.0;
const GRID_SECONDS_PER_TURN: f64 = 0.1;
const PREVIEW_BLINK: Duration = Duration::from_millis(300);

/// Which FX controls of the hardware show the FX page: a press, a turn or a
/// knob that really moved; not a release, a re-sync, a knob's jitter, where
/// the knobs of a controller stand when it arrives, nor whatever comes with a
/// browser control (the encoder's push).
#[derive(Debug, Default)]
pub(crate) struct FxPageGuard {
    browser_at: Option<Instant>,
    knobs: Vec<(Action, f32)>,
    /// The controllers connected, by name.
    connected: Vec<String>,
    arrival: Arrival,
}

/// A controller that arrives tells where all its knobs stand.
#[derive(Debug, Default, Clone, Copy)]
enum Arrival {
    /// Nothing arrived lately: a value away from the last one is a turn.
    #[default]
    Over,
    /// One arrived and has told nothing yet.
    Awaited,
    /// It tells its knobs, until then.
    Telling(Instant),
}

/// How long an arriving controller tells its knobs from the first one on (a
/// first report may be empty, the real one right behind it).
const ARRIVAL: Duration = Duration::from_millis(500);

/// How soon after a browser control the FX controls are left alone, and how
/// far a knob must move to count.
const FX_AFTER_BROWSER: Duration = Duration::from_millis(600);
const FX_KNOB_MOVE: f32 = 0.03;

impl FxPageGuard {
    /// The controllers connected now: with a new one, where the knobs stood
    /// is forgotten.
    pub(crate) fn controllers<'a>(&mut self, now: impl Iterator<Item = &'a str> + Clone) {
        if now.clone().eq(self.connected.iter().map(String::as_str)) {
            return;
        }
        if now
            .clone()
            .any(|name| !self.connected.iter().any(|c| c == name))
        {
            self.knobs.clear();
            self.arrival = Arrival::Awaited;
        }
        self.connected = now.map(str::to_owned).collect();
    }

    /// Whether a knob's value at `now` only tells where an arriving
    /// controller's knob stands.
    fn arriving(&mut self, now: Instant) -> bool {
        if matches!(self.arrival, Arrival::Awaited) {
            self.arrival = Arrival::Telling(now + ARRIVAL);
        }
        let telling = matches!(self.arrival, Arrival::Telling(until) if now < until);
        if !telling {
            self.arrival = Arrival::Over;
        }
        telling
    }

    pub(crate) fn deliberate(&mut self, action: Action, trigger: Trigger, now: Instant) -> bool {
        if matches!(
            action,
            Action::BrowserTree
                | Action::BrowserExpand
                | Action::BrowserUpDown
                | Action::LoadSelected { .. }
        ) {
            self.browser_at = Some(now);
        }
        if !action.touches_fx() {
            return false;
        }
        if self
            .browser_at
            .is_some_and(|at| now.saturating_duration_since(at) < FX_AFTER_BROWSER)
        {
            return false;
        }
        match trigger {
            Trigger::Press | Trigger::Delta(_) => true,
            Trigger::Set(value) => {
                let arriving = self.arriving(now);
                if let Some((_, last)) = self.knobs.iter_mut().find(|(a, _)| *a == action) {
                    let moved = (value - *last).abs() >= FX_KNOB_MOVE;
                    if moved {
                        *last = value;
                    }
                    moved && !arriving
                } else {
                    self.knobs.push((action, value));
                    false
                }
            }
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BrowseMode {
    List,
    Favorites,
    Preview(Instant),
}

impl BrowseMode {
    fn after(self, favorites: bool, pressed: bool, now: Instant) -> Self {
        match (self, favorites, pressed) {
            (Self::List, false, true) => Self::Preview(now),
            (Self::List, true, true) => Self::Favorites,
            (Self::Preview(_), false, false) | (Self::Favorites, true, false) => Self::List,
            (mode, ..) => mode,
        }
    }

    fn preview_lit(self, now: Instant) -> bool {
        match self {
            Self::Preview(since) => {
                let half = PREVIEW_BLINK.as_millis() / 2;
                (now.duration_since(since).as_millis() / half).is_multiple_of(2)
            }
            _ => false,
        }
    }
}

/// The jump a scan of the playing deck `s` makes now (`Jog::scan`).
fn scan_jump(jog: &mut jog::Jog, s: &DeckState) -> Option<DeckCommand> {
    let per_second = s.grid.filter(|_| s.playing)?.local_bpm / 60.0;
    let behind = s.position_s * per_second;
    let ahead = (s.duration_s - s.position_s) * per_second;
    let beats = jog.scanned(behind, ahead, Instant::now())?;
    Some(DeckCommand::BeatJump {
        beats,
        stay_in_loop: false,
    })
}

impl App {
    pub(crate) fn handle_input(&mut self, ctx: &egui::Context) {
        let (dropped, hover) = ctx.input(|i| {
            let paths: Vec<PathBuf> = i
                .raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect();
            (paths, i.pointer.hover_pos())
        });
        let (folders, files): (Vec<PathBuf>, Vec<PathBuf>) =
            dropped.into_iter().partition(|p| p.is_dir());
        for folder in folders {
            if let Some(BrowserAction::FoldersChanged(list)) = self.browser.add_folder(folder) {
                self.set_music_folders(&list);
            }
        }
        if let Some(path) = files.into_iter().find(|p| is_audio(p)) {
            let on_deck = hover.and_then(|pos| {
                self.decks[..self.settings.deck_count]
                    .iter()
                    .position(|d| d.contains(pos))
            });
            match on_deck {
                Some(deck) => self.load_dropped_file(deck, path),
                None => self.open_file(0, path),
            }
        }
    }

    #[allow(clippy::too_many_lines)]
    pub(crate) fn execute(&mut self, action: Action, trigger: Trigger, state: &EngineState) {
        let now = Instant::now();
        if matches!(action, Action::BrowserTree | Action::BrowserExpand) {
            self.browser.peek_sources();
        }
        if self.fx_page_guard.deliberate(action, trigger, now) {
            self.show_fx_page();
        }
        if trigger == Trigger::Press
            && let Some(controls) = &mut self.controls
        {
            controls.fired(action);
        }
        let reset = trigger == Trigger::Reset;
        let trigger = match trigger {
            Trigger::Reset => reset_position(action).map_or(Trigger::Reset, Trigger::Set),
            t => t,
        };
        let Some((action, trigger)) = self.pad_layer_action(action, trigger, state) else {
            return;
        };
        if !self.settings.features.allows(&action) {
            return;
        }
        // While the library is up, a deck's CUE button loads the selected track there.
        let action = match action {
            Action::Cue { deck } if self.browsing() => {
                if trigger != Trigger::Press {
                    return;
                }
                Action::LoadSelected { deck }
            }
            other => other,
        };
        // A DVS deck has no PLAY, CUE or CUP on screen: the record plays
        // it, so a controller's or the keyboard's buttons for them do
        // nothing.
        if let Action::PlayPause { deck: d } | Action::Cue { deck: d } | Action::Cup { deck: d } =
            action
            && d < DECKS
            && self.deck_type(d) == crate::status::DeckType::Timecode
        {
            return;
        }
        if self.mixer.apply(action, trigger, &mut self.outbox)
            || self.fx.apply(action, trigger, &mut self.outbox)
            || self.cue_action(action, trigger, state)
            || self.sample_action(action, trigger, state)
        {
            return;
        }
        let pressed = trigger == Trigger::Press;
        let deck = |d: usize, c: DeckCommand| Command::Deck(d, c);
        let platter_deck: [bool; DECKS] = std::array::from_fn(|d| self.platter_deck(d));
        let platter_deck = |d: usize| d < DECKS && platter_deck[d];
        let spt = self.platter_seconds_per_turn();
        let out = &mut self.outbox;
        match action {
            Action::MasterTap if pressed => self.master_tap(),
            Action::RecordStop if pressed => self.toggle_recording(),
            Action::RecordCut if pressed => self.recorder.cut(),
            Action::LoopRecorder { part } => {
                let external = self.settings.external_mixer.on;
                if let Some(c) =
                    super::loop_rec::command(part, trigger, &state.loop_recorder, external)
                {
                    out.push(Command::LoopRecorder(c));
                }
            }
            Action::RecordGain => {
                let current = self.settings.recording_gain;
                match trigger {
                    Trigger::Set(v) => self.set_recording_gain(v),
                    Trigger::Delta(d) => self.set_recording_gain(current + d / 64.0),
                    _ => {}
                }
            }
            Action::LoadLastRecording { deck: d } if pressed && d < DECKS => {
                self.load_last_recording(d);
            }
            Action::LoadNext { deck: d } if pressed && d < DECKS => {
                if let Some(track) = self.browser.step_selection(1) {
                    self.load_selected(d, track, LoadAs::Primary);
                }
            }
            Action::LoadSelectedAs { deck: d, mode }
                if pressed && d < DECKS && self.browse_mode == BrowseMode::List =>
            {
                if let Some(track) = self.browser.selected() {
                    self.load_selected(d, track, mode.into());
                    self.show_deck_after_load(d);
                }
            }
            Action::Stem {
                deck: d,
                stem,
                part,
            } if d < DECKS => {
                self.decks[d].apply_stem(stem, part, trigger, &mut self.outbox);
            }
            Action::LoadPrevious { deck: d } if pressed && d < DECKS => {
                if let Some(track) = self.browser.step_selection(-1) {
                    self.load_selected(d, track, LoadAs::Primary);
                }
            }
            Action::MasterTick if pressed => out.push(Command::MasterTick(!state.master_tick)),
            Action::ClockSend if pressed => {
                let on = !self.midi_clock.send;
                self.midi_clock.set_send(on, out);
            }
            Action::ClockResync if pressed => crate::midi_clock::MidiClock::resync(out),
            Action::WaveZoom { zoom_in } if pressed => self.zoom_waveforms(zoom_in),
            Action::ClockExternal if pressed => {
                out.push(Command::Sync(SyncCommand::SetExternal(
                    !state.sync.external,
                )));
                if !state.sync.external {
                    self.set_link(false);
                }
            }
            Action::ClockLink if pressed => self.set_link(!self.link.enabled()),
            Action::ClockMaster if pressed => self.clock_master(state),
            Action::LiveInput { deck: d } if pressed => self.toggle_live_input(d, state),
            Action::TimecodeOn { deck: d } if pressed && d < DECKS => {
                let on = !self.settings.timecode.decks[d].on;
                self.set_timecode(d, on, state);
            }
            Action::TimecodeMode { deck: d } => match trigger {
                Trigger::Press => self.set_timecode_mode(d, None),
                Trigger::Set(v) => self.set_timecode_mode(d, Some(v)),
                _ => {}
            },
            Action::LinkDownbeat if pressed && self.link.enabled() => {
                self.link
                    .force_beat_at_time(0.0, fades_link::host_micros(), 4.0);
            }
            Action::DeckTick { deck: d } if pressed && d < DECKS => {
                out.push(Command::DeckTick(d, !state.ticks[d]));
            }
            Action::BeatTap { deck: d } if pressed && d < DECKS => {
                self.beat_tap(d, &state.decks[d]);
            }
            Action::PlayPause { deck: d } if pressed => out.push(deck(d, DeckCommand::TogglePlay)),
            Action::Cue { deck: d } => match trigger {
                Trigger::Press => out.push(deck(d, DeckCommand::CueDown)),
                Trigger::Release => out.push(deck(d, DeckCommand::CueUp)),
                _ => {}
            },
            Action::Cup { deck: d } => match trigger {
                Trigger::Press => out.push(deck(d, DeckCommand::CupDown)),
                Trigger::Release => out.push(deck(d, DeckCommand::CupUp)),
                _ => {}
            },
            Action::Sync { deck: d }
            | Action::TempoSync { deck: d }
            | Action::PhaseSync { deck: d }
                if platter_deck(d) => {}
            Action::Sync { deck: d } if pressed && d < DECKS => {
                let press = crate::dn2::master::sync_press(self.dn2.decks[d], self.dn2.playing[d]);
                out.extend(press.command(d, crate::deck_view::sync_press(&state.sync, d)));
            }
            Action::TempoSync { deck: d } if pressed && d < DECKS => {
                out.push(Command::Sync(SyncCommand::TempoSync(d)));
            }
            Action::PhaseSync { deck: d } if pressed && d < DECKS => {
                out.push(Command::Sync(SyncCommand::PhaseSync(d)));
            }
            Action::Master { deck: d } if pressed && d < DECKS => {
                let master = (state.sync.master != Some(d)).then_some(d);
                out.push(Command::Sync(SyncCommand::SetMaster(master)));
            }
            Action::Keylock { deck: d } if pressed && d < DECKS => {
                out.push(deck(d, DeckCommand::SetKeylock(!state.decks[d].keylock)));
            }
            Action::Hotcue { deck: d, slot } if pressed => {
                out.push(deck(d, DeckCommand::Hotcue(slot)));
            }
            Action::Reverse { deck: d } => match trigger {
                Trigger::Press => out.push(deck(d, DeckCommand::Reverse(true))),
                Trigger::Release => out.push(deck(d, DeckCommand::Reverse(false))),
                _ => {}
            },
            Action::DeckSize { deck: d } if pressed && d < DECKS => {
                let next = self.decks[d].size().next();
                self.decks[d].set_size(next);
            }
            Action::Freeze { deck: d } if pressed && d < DECKS => {
                // Freeze is a pad mode: the switch enters it or goes back.
                let mode = self.decks[d].pad_mode.freeze_toggled();
                self.pick_pad_mode(d, mode);
            }
            Action::PadMode { deck: d, mode } if pressed && d < DECKS => {
                if let Some(mode) = fades_control::pad_modes::PadMode::from_index(mode) {
                    self.pick_pad_mode(d, mode);
                }
            }
            Action::PadMove { deck: d, beats } if pressed && d < DECKS => {
                let looping = state.decks[d].loop_active;
                out.extend(crate::moves::pad_move(beats, looping).map(|c| deck(d, c)));
            }
            Action::DeckPanel { deck: d, panel } if pressed && d < DECKS => {
                if let Some(&tab) = crate::deck_view::PanelTab::ALL.get(panel) {
                    self.decks[d].toggle_panel(tab);
                }
            }
            Action::Slice { deck: d, slot } => match trigger {
                Trigger::Press => {
                    // In Freeze with the deck no longer frozen (it could not
                    // freeze then: no track), a slice freezes it first.
                    if d < DECKS
                        && state.decks[d].freeze.is_none()
                        && self.decks[d].pad_mode.mode()
                            == fades_control::pad_modes::PadMode::Freeze
                    {
                        out.push(deck(
                            d,
                            DeckCommand::SetFreeze {
                                on: true,
                                loop_beats: self.decks[d].loop_beats(),
                            },
                        ));
                    }
                    out.push(deck(
                        d,
                        DeckCommand::FreezeSlice {
                            slice: slot,
                            pressed: true,
                        },
                    ));
                }
                Trigger::Release => out.push(deck(
                    d,
                    DeckCommand::FreezeSlice {
                        slice: slot,
                        pressed: false,
                    },
                )),
                _ => {}
            },
            Action::DeleteHotcue { deck: d, slot } if pressed => {
                out.push(deck(d, DeckCommand::DeleteHotcue(slot)));
            }
            Action::LoopIn { deck: d } if pressed => out.push(deck(d, DeckCommand::LoopIn)),
            Action::LoopOut { deck: d } if pressed => out.push(deck(d, DeckCommand::LoopOut)),
            Action::LoopActive { deck: d } if pressed && d < DECKS => {
                let command = if state.decks[d].loop_end_s.is_some() {
                    DeckCommand::LoopToggle
                } else {
                    DeckCommand::AutoLoop {
                        beats: self.decks[d].loop_beats(),
                    }
                };
                out.push(deck(d, command));
            }
            Action::FastLoop { deck: d } if pressed && d < DECKS => {
                let beats = self.decks[d].loop_beats();
                out.push(deck(d, DeckCommand::FastLoop { beats }));
            }
            Action::SlipRoll { deck: d, beats } if d < DECKS => {
                let on = match trigger {
                    Trigger::Press => true,
                    Trigger::Release => false,
                    _ => return,
                };
                let s = &state.decks[d];
                let now = (s.slip, s.loop_active, self.decks[d].loop_beats());
                let commands = self.slip_rolls[d].commands(on, beats, now);
                if on {
                    self.decks[d].set_loop_beats(beats);
                }
                out.extend(commands.into_iter().map(|c| deck(d, c)));
            }
            Action::LoopSize { deck: d, beats } if pressed => {
                if let Some(view) = self.decks.get_mut(d) {
                    view.set_loop_beats(beats);
                }
                out.push(deck(d, DeckCommand::AutoLoop { beats }));
            }
            Action::BeatJump { deck: d, beats } => {
                let stay_in_loop = crate::moves::is_fine_jump(beats);
                let beats = match trigger {
                    Trigger::Press => beats,
                    Trigger::Delta(steps) => beats.abs() * f64::from(steps),
                    Trigger::Release | Trigger::Set(_) | Trigger::Reset => return,
                };
                out.push(deck(
                    d,
                    DeckCommand::BeatJump {
                        beats,
                        stay_in_loop,
                    },
                ));
            }
            Action::DuplicateDeck { deck: d, from } if pressed && d < DECKS => {
                self.duplicate_deck(d, from);
            }
            Action::CopyPhase { deck: d } if pressed && d < DECKS => {
                let master_beat = master_beat(state);
                self.edit_grid(d, crate::grid_edit::GridEdit::CopyPhase(master_beat));
            }
            Action::MoveMode { deck: d, mode } if pressed && d < DECKS => {
                self.decks[d].set_move_mode(mode);
            }
            Action::MoveSize { deck: d, size } if pressed && d < DECKS => {
                self.decks[d].set_move_size(size);
            }
            Action::Move { deck: d, direction } if d < DECKS => {
                let view = &self.decks[d];
                let steps = match trigger {
                    Trigger::Press => {
                        if direction < 0.0 {
                            -1
                        } else {
                            1
                        }
                    }
                    Trigger::Delta(steps) => steps.round() as i32,
                    Trigger::Release | Trigger::Set(_) | Trigger::Reset => return,
                };
                out.extend(view.move_command(steps).map(|c| deck(d, c)));
            }
            Action::Tempo { deck: d } | Action::TempoRelative { deck: d } if platter_deck(d) => {
                self.decks[d].apply_platter_tempo(trigger, out);
            }
            Action::Tempo { deck: d } if d < DECKS => {
                let relative = self.settings.tempo_fader_relative && !reset;
                self.decks[d].apply_tempo(trigger, relative, out);
            }
            Action::TempoFaderMove { deck: d } if d < DECKS => {
                self.decks[d].move_tempo_fader_only(trigger);
            }
            Action::TempoRelative { deck: d } if d < DECKS => {
                if let Trigger::Delta(steps) = trigger {
                    self.decks[d].apply_relative_tempo(steps, out);
                }
            }
            Action::KeyAdjust { deck: d } if d < DECKS => {
                self.decks[d].apply_key_adjust(&state.decks[d], trigger, out);
            }
            Action::KeyFine { deck: d } if d < DECKS => {
                if let Trigger::Delta(steps) = trigger {
                    let st = crate::key_shift::fine_step(state.decks[d].key_adjust, steps);
                    out.push(deck(d, DeckCommand::SetKeyAdjust(st)));
                }
            }
            Action::KeySemitone { deck: d, direction } if pressed && d < DECKS => {
                let st =
                    crate::key_shift::semitone_step(state.decks[d].key_adjust, direction > 0.0);
                out.push(deck(d, DeckCommand::SetKeyAdjust(st)));
            }
            Action::KeyReset { deck: d } if d < DECKS => {
                self.key_reset_held[d] = pressed.then(Instant::now);
            }
            Action::TempoBend { deck: d, direction } if d < DECKS => match trigger {
                Trigger::Press => {
                    let bend = direction * self.bend_amount(Duration::ZERO);
                    self.bend_held[d] = Some((direction, Instant::now(), bend));
                    self.send_bend(d, bend, state);
                }
                Trigger::Release => {
                    self.bend_held[d] = None;
                    self.send_bend(d, 0.0, state);
                }
                _ => {}
            },
            Action::BrowserUpDown => {
                let steps = match trigger {
                    Trigger::Delta(steps) => steps,
                    Trigger::Press => 1.0,
                    _ => return,
                };
                match self.browse_mode {
                    BrowseMode::List => self.browser.move_selection(steps.round() as i32),
                    BrowseMode::Favorites => self.browser.step_favorite(steps.round() as i32),
                    BrowseMode::Preview(_) => {
                        if let Some(action) = self.browser.seek_preview(steps) {
                            self.handle_browser_actions(vec![action]);
                        }
                    }
                }
            }
            Action::BrowserPreview | Action::BrowserFavorites
                if matches!(trigger, Trigger::Press | Trigger::Release) =>
            {
                let favorites = action == Action::BrowserFavorites;
                let before = self.browse_mode;
                self.browse_mode = before.after(favorites, pressed, Instant::now());
                let action = match (before, self.browse_mode) {
                    (BrowseMode::List, BrowseMode::Preview(_)) => self.browser.preview_selected(),
                    (BrowseMode::Preview(_), BrowseMode::List) => {
                        Some(self.browser.unload_preview())
                    }
                    _ => None,
                };
                self.handle_browser_actions(action.into_iter().collect());
            }
            Action::LoadSelected { deck: d }
                if pressed && d < DECKS && self.browse_mode == BrowseMode::List =>
            {
                if let Some(track) = self.browser.selected() {
                    self.load_selected(d, track, LoadAs::Primary);
                    self.show_deck_after_load(d);
                }
            }
            Action::JogMode { deck: d, turntable } if pressed && d < DECKS => {
                self.jog[d].turntable = turntable;
                if !turntable && let Some(c) = self.platters[d].leave() {
                    out.push(deck(d, c));
                }
            }
            Action::MotorOff { deck: d } if pressed && platter_deck(d) => {
                self.platters[d].motor_off();
            }
            Action::JogTouch { deck: d } if platter_deck(d) => {
                let down = match trigger {
                    Trigger::Press => true,
                    Trigger::Release => false,
                    _ => return,
                };
                let now = Instant::now();
                let jog = self.jog[d].touch(down);
                let platter = &mut self.platters[d];
                platter.touch(down);
                platter.update(state.decks[d].playing, spt, now);
                out.extend(platter.sync_scratch().map(|c| deck(d, c)));
                if platter.route() == crate::platter::Route::Paused {
                    out.push(deck(d, jog));
                }
            }
            Action::JogTurn { deck: d } if platter_deck(d) => {
                let Trigger::Delta(turns) = trigger else {
                    return;
                };
                let now = Instant::now();

                let seconds = f64::from(turns) * spt;
                let s = &state.decks[d];
                let platter = &mut self.platters[d];
                platter.turn(f64::from(turns));
                platter.update(s.playing, spt, now);
                out.extend(platter.sync_scratch().map(|c| deck(d, c)));
                match platter.route() {
                    crate::platter::Route::Ignore => {}
                    crate::platter::Route::Playing => {
                        out.push(deck(d, DeckCommand::ScratchMove(seconds)));
                    }
                    crate::platter::Route::Paused => {
                        let bend = crate::jog::Bend {
                            spin: 1.0,
                            nudge: 1.0,
                        };
                        let commands = self.jog[d].turn(seconds, bend, false, s.scratching, now);
                        out.extend(commands.into_iter().map(|c| deck(d, c)));
                    }
                }
            }
            Action::JogTouch { deck: d } if d < DECKS => {
                let down = match trigger {
                    Trigger::Press => true,
                    Trigger::Release => false,
                    _ => return,
                };
                out.push(deck(d, self.jog[d].touch(down)));
            }
            Action::JogTurn { deck: d } if d < DECKS => {
                let Trigger::Delta(turns) = trigger else {
                    return;
                };
                let seconds = f64::from(turns) * self.settings.jog_seconds_per_turn;
                let s = &state.decks[d];
                let held = self.jog[d].holds();
                for c in self.jog[d].turn(
                    seconds,
                    crate::jog::Bend {
                        spin: crate::jog::bend_factor(self.settings.jog_sensitivity),
                        nudge: crate::jog::nudge_scale(
                            self.settings.jog_nudge_sensitivity,
                            self.settings.jog_seconds_per_turn,
                        ),
                    },
                    s.playing,
                    s.scratching,
                    Instant::now(),
                ) {
                    if held && matches!(c, DeckCommand::JogStart) {
                        log::info!(
                            "jog wheel {}: the deck had let go of it, taken again",
                            d + 1
                        );
                    }
                    if matches!(c, DeckCommand::Nudge(_)) && state.sync.synced[d] {
                        out.push(Command::Sync(SyncCommand::ReleasePhase(d)));
                    }
                    out.push(deck(d, c));
                }
            }
            Action::LoopMove { deck: d } | Action::LoopMoveBeat { deck: d } if d < DECKS => {
                let steps = match trigger {
                    Trigger::Press => 1,
                    Trigger::Delta(steps) => steps.round() as i32,
                    _ => return,
                };
                let looping = state.decks[d].loop_active;
                let mode = if looping {
                    MoveMode::Loop
                } else {
                    MoveMode::BeatJump
                };
                // By a beat moves a loop playing one beat a step; anything else
                // goes by the loop size.
                let size = if looping && matches!(action, Action::LoopMoveBeat { .. }) {
                    fades_control::MoveSize::of_loop(1.0)
                } else {
                    fades_control::MoveSize::LOOP
                };
                out.extend(
                    crate::moves::command(mode, size, steps, self.decks[d].loop_beats())
                        .map(|c| deck(d, c)),
                );
            }
            Action::TempoRange { deck: d } if d < DECKS => self.decks[d].apply_tempo_range(trigger),
            Action::LoopSizeStep { deck: d } if d < DECKS => {
                let Trigger::Delta(steps) = trigger else {
                    return;
                };
                let old = self.decks[d].loop_beats();
                let new = (old * 2f64.powf(f64::from(steps).round())).clamp(
                    crate::deck_view::SIZES[0].0,
                    crate::deck_view::SIZES[crate::deck_view::SIZES.len() - 1].0,
                );
                self.decks[d].set_loop_beats(new);
                if state.decks[d].loop_active && (new - old).abs() > f64::EPSILON {
                    out.push(deck(d, DeckCommand::LoopScale(new / old)));
                }
            }
            Action::ReturnToStart { deck: d } if pressed => {
                out.push(deck(d, DeckCommand::Seek { seconds: 0.0 }));
            }
            Action::TempoReset { deck: d } if pressed && d < DECKS && !state.sync.synced[d] => {
                // The deck's tempo fader goes back to the middle too, or the
                // next move of a relative fader would carry on from where it
                // was and bring the old tempo back.
                let back = -self.decks[d].tempo_fader_position() * 100.0;
                self.decks[d].apply_relative_tempo(back, out);
                out.push(deck(d, DeckCommand::SetTempo(1.0)));
            }
            Action::TempoLock { deck: d }
                if pressed && d < DECKS && !state.sync.synced[d] && !platter_deck(d) =>
            {
                let absolute = !self.settings.tempo_fader_relative;
                self.decks[d].toggle_tempo_lock(absolute, out);
            }
            Action::BrowserTree => match trigger {
                Trigger::Delta(steps) => self.browser.move_source(steps.round() as i32),
                Trigger::Press => self.browser.move_source(1),
                _ => {}
            },
            Action::BrowserExpand if pressed => self.browser.toggle_tree_open(),
            Action::BrowserFavorite { slot } if pressed => self.browser.show_favorite_slot(slot),
            Action::BrowserFavoriteStep => match trigger {
                Trigger::Delta(steps) => self.browser.step_favorite(steps.round() as i32),
                Trigger::Press => self.browser.step_favorite(1),
                _ => {}
            },
            Action::PreviewLoad if pressed => {
                let action = self.browser.preview_selected();
                self.handle_browser_actions(action.into_iter().collect());
            }
            Action::PreviewSeek => {
                if let Trigger::Delta(steps) = trigger
                    && let Some(action) = self.browser.seek_preview(steps)
                {
                    self.handle_browser_actions(vec![action]);
                }
            }
            Action::JogSearch { deck: d } if d < DECKS => {
                if let Trigger::Delta(turns) = trigger {
                    let s = &state.decks[d];
                    let jog = &mut self.jog[d];
                    let moved = f64::from(turns) * SEARCH_SECONDS_PER_TURN;
                    // A playing deck is scanned by whole bars: it stays in
                    // sync. One without a grid, or held, has no beat to keep.
                    if let Some(grid) = s.grid.filter(|_| s.playing)
                        && !platter_deck(d)
                        && !jog.holds()
                    {
                        jog.scan(moved * grid.local_bpm / 60.0, Instant::now());
                        out.extend(scan_jump(jog, s).map(|c| deck(d, c)));
                        return;
                    }
                    let seconds = jog.search(s.position_s, moved);
                    out.push(deck(d, DeckCommand::Seek { seconds }));
                    // A deck held under the jog would pull back to where the
                    // hand took it: it is taken again where the search lands.
                    if !platter_deck(d) && jog.holds() {
                        out.push(deck(d, DeckCommand::JogStart));
                    }
                }
            }
            Action::Seek { deck: d } if d < DECKS => {
                if let Trigger::Set(share) = trigger
                    && let Some(seconds) = seek_seconds(share, state.decks[d].duration_s)
                {
                    out.push(deck(d, DeckCommand::Seek { seconds }));
                }
            }
            Action::GridAdjust { deck: d } if d < DECKS => {
                // The marker of the stretch at the playhead moves.
                let s = state.decks[d];
                let edit = |turns: f32| {
                    crate::grid_edit::GridEdit::MoveMarkerBy(
                        f64::from(turns) * GRID_SECONDS_PER_TURN,
                    )
                };
                if let Trigger::Delta(turns) = trigger
                    && let Some(moved) = self.decks[d]
                        .grid(&s)
                        .and_then(Grid::to_map)
                        .and_then(|m| crate::grid_edit::apply(&m, edit(turns), s.position_s))
                {
                    out.push(self.decks[d].set_grid(Some(Grid::shared(moved.clone()))));
                    self.turning(|app| app.store_grid(d, &moved));
                }
            }
            Action::PrepListToggle if pressed => self.browser.toggle_preparation(),
            Action::PrepListJump if pressed => self.browser.show_preparation(),
            // The compact hub's browser is its library page.
            Action::BrowserView if pressed && self.compact_hub() => self.toggle_library(),
            Action::BrowserView if pressed => {
                self.show_browser_maximized(!self.browser_maximized);
            }
            Action::LayoutNext if pressed => self.next_layout(),
            Action::BigViewPosition if pressed => self.toggle_big_view_position(),
            Action::StemLanesToggle if pressed => self.toggle_stem_lanes(),
            // With two decks, channels C and D have no strip to switch.
            Action::StemKnobs { channel } if pressed && channel < self.settings.deck_count => {
                self.mixer.switch_stem_knobs(channel);
            }
            Action::InterleaveToggle if pressed => self.toggle_interleaved(),
            Action::FxRowToggle if pressed => {
                crate::mixer_menu::Entry::FxRow.apply(&mut self.settings);
            }
            Action::DeckFocus { deck: d } if pressed && d < DECKS => self.focus.select(d),
            Action::FocusToggle if pressed => self.focus.toggle(),
            Action::Snap if pressed => {
                self.settings.snap = !self.settings.snap;
                self.send_deck_settings();
            }
            Action::Quantize if pressed => {
                self.settings.quantize = !self.settings.quantize;
                self.send_deck_settings();
            }
            _ => {}
        }
    }

    /// Clock master on and off. On: the internal clock takes the lead and
    /// auto master, which would hand it straight back to a playing deck,
    /// goes off. Off: auto master comes back and picks the leading deck.
    fn clock_master(&mut self, state: &EngineState) {
        let leads = fades_control::feedback::clock_leads(state.sync.master, state.sync.auto);
        self.settings.auto_master = leads;
        self.send_deck_settings();
        if !leads {
            self.outbox
                .push(Command::Sync(SyncCommand::SetMaster(None)));
        }
    }

    fn bend_amount(&self, held: Duration) -> f64 {
        crate::tempo_bend::amount(
            self.settings.bend_sensitivity,
            self.settings.bend_progressive,
            held,
        )
    }

    fn send_bend(&mut self, d: usize, bend: f64, state: &EngineState) {
        if state.sync.synced[d] {
            self.outbox
                .push(Command::Sync(SyncCommand::Bend(d, 1.0 + bend)));
            return;
        }
        let command = if bend == 0.0 {
            self.bend_base[d].take().map(DeckCommand::SetTempo)
        } else {
            let base = *self.bend_base[d].get_or_insert(state.decks[d].tempo);
            Some(DeckCommand::SetTempo(base + bend))
        };
        self.outbox.extend(command.map(|c| Command::Deck(d, c)));
    }

    pub(crate) fn update_key_resets(&mut self) {
        for d in 0..DECKS {
            if self.key_reset_held[d]
                .is_some_and(|since| since.elapsed() >= crate::key_shift::RESET_HOLD)
            {
                self.key_reset_held[d] = None;
                self.outbox
                    .push(Command::Deck(d, DeckCommand::SetKeyAdjust(0.0)));
            }
        }
    }

    pub(crate) fn update_bends(&mut self, state: &EngineState) {
        for d in 0..DECKS {
            let Some((direction, since, sent)) = self.bend_held[d] else {
                continue;
            };
            let bend = direction * self.bend_amount(since.elapsed());
            if (bend - sent).abs() > f64::EPSILON {
                self.bend_held[d] = Some((direction, since, bend));
                self.send_bend(d, bend, state);
            }
        }
    }

    /// Whether the audio callback is close to its budget, and how many times
    /// the audio has dropped out so far.
    fn audio_health(&mut self) -> (bool, u64) {
        self.engine.as_mut().ok().map_or((false, 0), |e| {
            let stats = e.controller().stats();
            (
                fades_control::feedback::audio_overloaded(stats.load_permille),
                stats.xruns,
            )
        })
    }

    /// What the controllers and the keyboard sent: first what arrived while
    /// the app slept.
    fn controller_events(&mut self, ctx: &egui::Context) -> crate::app::ControllerEvents {
        let clock = self.midi_clock.handlers();
        let mut events = self.idle.take_stashed();
        let page = self.browser.addon_place().map(|(page, _)| page);
        let controls = self
            .controls
            .get_or_insert_with(|| Controls::open(ctx, clock));
        events.extend(controls.events(ctx, |key| {
            page.as_ref()
                .is_some_and(|page| crate::addon::takes_key(page, key))
        }));
        // After its events are read: a controller connects before it sends.
        self.fx_page_guard.controllers(controls.connected_names());
        if !events.is_empty() {
            self.idle.touch();
        }
        events
    }

    pub(crate) fn handle_controls(&mut self, ctx: &egui::Context, state: &EngineState) {
        let events = self.controller_events(ctx);
        self.carry_out_events(ctx, &events, state);
    }

    /// What two fingers on a waveform asked for: a zoom, or the track held
    /// and moved.
    pub(crate) fn move_by_fingers(&mut self, state: &EngineState) {
        use crate::two_fingers::Move;
        let Some((d, moved)) = self.fingers.take_move() else {
            return;
        };
        let seconds = match moved {
            Move::Zoom(kind, by) => return self.decks[d].zoom(kind, f64::from(by).recip()),
            Move::Hold(seconds) => Some(seconds),
            Move::LetGo => None,
        };
        self.gestures.begin(self.outbox.len());
        self.decks[d].hold_by_fingers(seconds, &state.decks[d], &mut self.outbox);
        self.gestures.end(self.outbox.len());
    }

    /// Bends the playing decks' speed by a finger slid on their waveforms
    /// (the jog ring's nudge, held to the same speed).
    pub(crate) fn bend_by_finger(&mut self, state: &EngineState) {
        for d in 0..DECKS {
            let points = self.decks[d].take_bend();
            let s = &state.decks[d];
            if points == 0.0 || !s.playing || s.scratching {
                continue;
            }
            if state.sync.synced[d] {
                self.outbox
                    .push(Command::Sync(SyncCommand::ReleasePhase(d)));
            }
            let seconds = crate::deck_view::bend_seconds(points);
            let nudge = self.jog[d].nudge(seconds, Instant::now());
            self.outbox.push(Command::Deck(d, nudge));
        }
    }

    /// What the jog wheels still do after their last turn: a scrub that
    /// ended lets go of its deck, a scan catches up.
    fn tick_jogs(&mut self, ctx: &egui::Context, state: &EngineState, now: Instant) {
        for d in 0..DECKS {
            let (command, pending) = self.jog[d].tick(now);
            if let Some(c) = command {
                self.outbox.push(Command::Deck(d, c));
            }
            if pending {
                ctx.request_repaint_after(jog::IDLE);
            }
            let s = &state.decks[d];
            if !s.playing || s.grid.is_none() {
                self.jog[d].forget_scan();
            }
            // What a scan turned too fast to move at once.
            if let Some(c) = scan_jump(&mut self.jog[d], s) {
                self.outbox.push(Command::Deck(d, c));
            }
            if self.jog[d].scans() {
                ctx.request_repaint_after(jog::SCAN_STEP);
            }
        }
    }

    pub(crate) fn carry_out_events(
        &mut self,
        ctx: &egui::Context,
        events: &crate::app::ControllerEvents,
        state: &EngineState,
    ) {
        for (source, event, routed) in events {
            self.carry_out(source, event, routed, state);
        }
        let Some(controls) = &mut self.controls else {
            return;
        };
        let triggers = controls.repeats(ctx);
        self.motor_decks = controls.motor_decks();
        for (action, trigger) in triggers {
            self.execute(action, trigger, state);
        }
        let now = Instant::now();
        self.tick_jogs(ctx, state, now);
        self.tick_platters(ctx, state, now);
        self.tick_link(ctx, state);
        let turntable = self.jog.map(|j| j.turntable);
        let platter_rpm = self.platter_rpm();
        let platters = std::array::from_fn(|d| fades_control::feedback::PlatterFeedback {
            motor_on: self.platters[d].motor_on(),
            rpm: platter_rpm
                * crate::platter::tempo_ratio(self.decks[d].tempo_fader_position()) as f32,
            motor_off: self.platters[d].motor_offs(),
        });
        for (view, deck) in self.decks.iter_mut().zip(&state.decks) {
            view.watch_tempo_lock(deck.tempo);
            view.watch_own_tempo(deck.tempo);
        }
        let (audio_overloaded, audio_dropouts) = self.audio_health();
        let load_refused: [bool; DECKS] = std::array::from_fn(|d| self.load_refused(d));
        let browsing = self.browsing();
        let pair_shown = self.pair_shown(state);
        if let Some(controls) = &mut self.controls {
            controls.show(
                state,
                (self.settings.quantize, self.settings.snap),
                turntable,
                &crate::controls::AppFeedback {
                    jog_tension: self.settings.jog_tension,
                    mixer_fx: self.mixer.mixer_fx(),
                    browser: fades_control::feedback::BrowserFeedback {
                        maximized: browsing,
                        favorites: self.browse_mode == BrowseMode::Favorites,
                        preview: self.browse_mode.preview_lit(now),
                    },
                    knobs: self.mixer.knobs(),
                    focus: self.focus.deck,
                    platters,
                    tempo_ranges: std::array::from_fn(|d| self.decks[d].tempo_range_index()),
                    audio_overloaded,
                    fx_units: u8::try_from(self.settings.fx_units).unwrap_or(2),
                    deck_count: u8::try_from(self.settings.deck_count).unwrap_or(4),
                    pair_shown,
                    stem_levels: std::array::from_fn(|d| {
                        self.decks[d].stem_controls.map(|c| c.volume)
                    }),
                    stem_switch: self.mixer.stem_switch(),
                    audio_dropouts,
                    pattern_steps: std::array::from_fn(|u| self.fx.mapped_steps(u)),
                    loop_sizes: std::array::from_fn(|d| {
                        fades_control::feedback::loop_size_index(self.decks[d].loop_beats())
                    }),
                    // With the stems switched off the knobs stay the mixer's.
                    stems: std::array::from_fn(|d| {
                        let on = self.settings.features.on(crate::features::Feature::Stems);
                        self.decks[d].stem_feedback().filter(|_| on)
                    }),
                    sample_deck: std::array::from_fn(|d| {
                        self.decks[d]
                            .sample_deck
                            .as_ref()
                            .zip(state.sample_deck[d].as_ref())
                            .map(|(view, s)| view.feedback(s, &self.decks[d].stem_controls))
                    }),
                    end_warnings: std::array::from_fn(|d| {
                        crate::track_end::warning(&state.decks[d], self.settings.end_warning_s)
                    }),
                    tempo_locked: std::array::from_fn(|d| self.decks[d].tempo_locked()),
                    live: std::array::from_fn(|d| self.decks[d].live),
                    pad_fx: std::array::from_fn(|d| self.pad_fx[d].lit()),
                    tempo_fader_relative: self.settings.tempo_fader_relative,
                    s4: self.settings.s4,
                    load_refused,
                    hotcue_colours: std::array::from_fn(|d| self.decks[d].hotcue_colours()),
                },
            );
            if controls.wants_deck_text() {
                controls.show_deck_text(&std::array::from_fn(|d| {
                    deck_text(self.decks[d].loaded_names(), &state.decks[d])
                }));
            }
            if let Some(due) = controls.output_due() {
                ctx.request_repaint_after(due);
            }
        }
        if matches!(self.browse_mode, BrowseMode::Preview(_)) {
            ctx.request_repaint_after(PREVIEW_BLINK / 2);
        }
        self.update_screens(ctx, state);
    }

    /// The software master stays at full while the audio plays through a
    /// controller that sets the main level with its own MAIN knob.
    pub(crate) fn follow_hardware_main(&mut self) {
        let output = self
            .engine
            .as_ref()
            .map_or("", |e| e.info().device.as_str());
        let on = self
            .controls
            .as_ref()
            .is_some_and(|c| c.hardware_main(output));
        self.mixer.set_hardware_main(on, &mut self.outbox);
    }

    fn platter_deck(&self, d: usize) -> bool {
        self.jog[d].turntable && self.motor_decks[d]
    }

    fn platter_rpm(&self) -> f32 {
        if self.settings.platter_45 {
            fades_control::s4mk3::motor::RPM_45
        } else {
            fades_control::s4mk3::motor::RPM_33
        }
    }

    fn platter_seconds_per_turn(&self) -> f64 {
        crate::platter::seconds_per_turn(self.platter_rpm())
    }

    fn tick_platters(&mut self, ctx: &egui::Context, state: &EngineState, now: Instant) {
        let spt = self.platter_seconds_per_turn();
        for d in 0..DECKS {
            if !self.platter_deck(d) {
                continue;
            }
            let platter = &mut self.platters[d];
            platter.update(state.decks[d].playing, spt, now);
            if let Some(c) = platter.sync_scratch() {
                self.outbox.push(Command::Deck(d, c));
            }
            if platter.pending() {
                ctx.request_repaint_after(crate::platter::CHECK);
            }
            if state.sync.synced[d] {
                self.outbox
                    .push(Command::Sync(SyncCommand::SetSync(d, false)));
            }
        }
    }

    fn update_screens(&mut self, ctx: &egui::Context, state: &EngineState) {
        if !self
            .settings
            .features
            .on(crate::features::Feature::ControllerScreens)
        {
            return;
        }
        let preview = fades_formats::env::var_os("FADES_SCREEN_PREVIEW").map(PathBuf::from);
        let Some(controls) = &self.controls else {
            return;
        };
        let (size, decks) = match controls.screens() {
            Some((size, decks))
                if size == (screen::WIDTH, screen::HEIGHT) || size == screen::WIDE =>
            {
                (size, decks)
            }
            None if preview.is_some() => ((screen::WIDTH, screen::HEIGHT), vec![0, 1]),
            Some(_) | None => return,
        };
        let layout = if size == screen::WIDE {
            self.settings.screen_layout_wide
        } else {
            self.settings.screen_layout
        };
        ctx.request_repaint_after(SCREEN_PERIOD);
        let now = Instant::now();
        if now < self.next_screen {
            return;
        }
        self.next_screen = now + SCREEN_PERIOD;
        let style = waveform::WaveStyle::get(ctx);
        // The controllers' displays keep the dark look in every theme.
        let theme = crate::theme::DARK;
        let frames: Vec<_> = decks
            .iter()
            .map(|&d| {
                let info = self.decks[d].screen_info();
                let key = self.decks[d].key_label(&state.decks[d]);
                let deck = screen::ScreenDeck {
                    index: d,
                    state: &state.decks[d],
                    grid: self.decks[d].grid(&state.decks[d]),
                    name: info.map_or("", |i| i.0),
                    peaks: info.map(|i| i.1),
                    loop_beats: self.decks[d].loop_beats(),
                    end_warning: crate::track_end::warning(
                        &state.decks[d],
                        self.settings.end_warning_s,
                    ),
                    key: key.as_deref(),
                    key_color: self.decks[d]
                        .key_text()
                        .and_then(fades_formats::nml::MusicalKey::parse)
                        .map(crate::key_view::key_colour),
                    synced: state.sync.synced[d],
                    master: state.sync.master == Some(d),
                    zoom_s: self.decks[d].zoom_s,
                    stem: controls
                        .held_stem(d)
                        .and_then(|s| self.decks[d].stem_overlay(s)),
                    sample_deck: self.decks[d]
                        .sample_deck
                        .as_ref()
                        .zip(state.sample_deck[d].as_ref())
                        .map(|(view, sample_deck)| {
                            view.screen(
                                sample_deck,
                                &self.decks[d].stem_controls,
                                controls.held_slot(d),
                                self.decks[d].loop_beats(),
                                screen::deck_color(d, &theme),
                            )
                        }),
                    stems: self.decks[d].stem_overlays(),
                    partner: self.screen_partner(d, state),
                    clock_ms: std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0)),
                };
                if self.settings.screen_idle_logo && screen::idle(&deck) {
                    screen::render_logo(&theme, self.settings.screen_logo.as_deref())
                } else {
                    screen::render_panel(&deck, &style, &theme, layout, size)
                }
            })
            .collect();
        if let Some(dir) = preview {
            for (n, frame) in frames.iter().enumerate() {
                if let Err(e) = screen::write_ppm(&dir.join(format!("screen-{n}.ppm")), frame) {
                    log::warn!("screen preview: {e}");
                }
            }
        }
        controls.send_screens(frames);
    }

    /// The deck a screen of deck `d` compares with, as the screen needs it.
    fn screen_partner<'a>(
        &'a self,
        d: usize,
        state: &'a EngineState,
    ) -> Option<screen::Partner<'a>> {
        let loaded: [bool; DECKS] = std::array::from_fn(|n| state.decks[n].loaded);
        let playing: [bool; DECKS] = std::array::from_fn(|n| state.decks[n].playing);
        let p = screen::partner_of(d, state.sync.master, &loaded, &playing)?;
        Some(screen::Partner {
            index: p,
            state: &state.decks[p],
            grid: self.decks[p].grid(&state.decks[p]),
            peaks: self.decks[p].screen_info().map(|i| i.1),
            key: self.decks[p]
                .key_label(&state.decks[p])
                .and_then(|k| fades_formats::nml::MusicalKey::parse(&k)),
        })
    }

    pub(crate) fn leave_screens(&self) {
        let Some(controls) = &self.controls else {
            return;
        };
        if !self.settings.screen_quit_logo {
            return;
        }
        if let Some((size, decks)) = controls.screens()
            && (size == (screen::WIDTH, screen::HEIGHT) || size == screen::WIDE)
        {
            let logo =
                screen::render_logo(&crate::theme::DARK, self.settings.screen_logo.as_deref());
            controls.send_screens(vec![logo; decks.len()]);
        }
    }
}

/// What a controller's text screen shows of a deck.
fn deck_text<'a>(
    names: Option<(&'a str, &str, &std::path::Path)>,
    s: &DeckState,
) -> fades_control::deck_text::DeckText<'a> {
    fades_control::deck_text::DeckText {
        name: names.map_or("", |(title, ..)| title),
        bpm: s.effective_bpm().unwrap_or(0.0),
        tempo: s.tempo,
        left_s: s.duration_s - s.position_s,
        playing: s.playing,
    }
}

fn reset_position(action: Action) -> Option<f32> {
    if matches!(action, Action::TempoRange { .. }) {
        return Some(3.0 / 13.0);
    }
    if matches!(
        action,
        Action::Tempo { .. }
            | Action::KeyAdjust { .. }
            | Action::Balance { .. }
            | Action::MasterBalance
    ) {
        return Some(0.5);
    }
    let defaults = fades_control::feedback::Feedback {
        knobs: crate::mixer_view::MixerView::default_knobs(),
        ..Default::default()
    };
    fades_control::output::position(action, &defaults)
}

/// Where a share of the track (0 start, 1 end) falls, or nothing with no
/// track loaded.
fn seek_seconds(share: f32, duration_s: f64) -> Option<f64> {
    (duration_s > 0.0).then(|| f64::from(share.clamp(0.0, 1.0)) * duration_s)
}

fn master_beat(state: &EngineState) -> f64 {
    state
        .sync
        .master
        .and_then(|m| {
            let deck = state.decks.get(m)?;
            Some(deck.grid?.beat)
        })
        .unwrap_or(state.sync.clock_beat)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeking_takes_a_share_of_the_loaded_track() {
        assert_eq!(seek_seconds(0.5, 200.0), Some(100.0));
        assert_eq!(seek_seconds(1.5, 200.0), Some(200.0));
        assert_eq!(seek_seconds(-1.0, 200.0), Some(0.0));
        assert_eq!(seek_seconds(0.5, 0.0), None, "nothing loaded");
    }

    #[test]
    fn preview_and_favorites_take_the_encoder_while_held() {
        let t = Instant::now();
        let list = BrowseMode::List;
        let preview = list.after(false, true, t);
        assert_eq!(preview, BrowseMode::Preview(t));
        assert_eq!(preview.after(true, true, t), preview, "FAVORITE waits");
        assert_eq!(preview.after(true, false, t), preview);
        assert_eq!(preview.after(false, false, t), list);
        let favorites = list.after(true, true, t);
        assert_eq!(favorites, BrowseMode::Favorites);
        assert_eq!(favorites.after(false, true, t), favorites, "PREVIEW waits");
        assert_eq!(favorites.after(true, false, t), list);
    }

    #[test]
    fn preview_light_blinks_while_previewing() {
        let t = Instant::now();
        let mode = BrowseMode::Preview(t);
        assert!(mode.preview_lit(t));
        assert!(!mode.preview_lit(t + Duration::from_millis(160)));
        assert!(mode.preview_lit(t + Duration::from_millis(310)));
        assert!(!BrowseMode::List.preview_lit(t));
    }
}
