//! The AUTO modes wired to the decks and the mixer: what every load does,
//! the `AutoMix` transition, Auto DJ's tick, and a load by hand stopping
//! the automatic mix. The rules are in `crate::automation`.

mod mixing;
mod shapes;
mod waiting;

use std::collections::HashSet;
use std::time::{Duration, Instant};

use fades_control::{Action, Trigger};
use fades_engine::{Command, DECKS, DeckCommand, EngineState, SyncCommand};

use crate::automation::{self as auto, Mode, Tick};
use crate::browser::auto_button::{AutoRequest, AutoView};
use crate::i18n::tr;
use crate::{App, track_sections};

/// How long a load may take before its play step is given up.
const LOAD_GIVE_UP: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy)]
struct Pending {
    generation: u64,
    asked: Instant,
    automix: bool,
    /// Auto DJ's own load: the deck it mixes out of, on the planned bar.
    from: Option<usize>,
}

/// The automation's state between frames.
#[derive(Debug, Default)]
pub(crate) struct Automation {
    /// Loads before the first frame (files given at start) are left alone.
    armed: bool,
    pending: [Option<Pending>; DECKS],
    mixing: Option<mixing::Mixing>,
    /// Auto DJ's load is under way until then.
    loading_until: Option<Instant>,
    next_tick: Option<Instant>,
    last_frame: Option<Instant>,
    why: String,
    /// Auto DJ is loading its own pick, to mix out of this deck.
    own_load: Option<usize>,
    /// Each deck's load as last seen: loading, the track coming, and the
    /// engine's generation.
    loads: [(bool, Option<i64>, u64); DECKS],
    /// The generation of each deck's track once it has been on air (or
    /// Auto DJ's pick given up): the deck is free for the next one.
    used: [Option<u64>; DECKS],
    /// The track Auto DJ picked for each deck.
    picked: [Option<i64>; DECKS],
    /// Tracks whose section map was asked for this session.
    asked: HashSet<i64>,
}

impl App {
    fn mode(&self) -> Mode {
        self.settings.automation.mode
    }

    fn mix(&mut self, action: Action, value: f32) {
        self.mixer
            .apply(action, Trigger::Set(value), &mut self.outbox);
    }

    /// Auto DJ is busy with a transition: loading, waiting or mixing.
    fn auto_in_flight(&self, now: Instant) -> bool {
        let a = &self.automation;
        a.loading_until.is_some_and(|t| now < t)
            || a.mixing.is_some()
            || a.pending.iter().any(Option::is_some)
    }

    /// A load from the matches gets the mode: fader down, the bass killed for `AutoMix`,
    /// the headphone cue on this channel only, then sync and play. A load
    /// by hand while Auto DJ runs stops it first.
    pub(crate) fn automation_on_load(&mut self, deck: usize, generation: u64) {
        if !self.automation.armed || deck >= DECKS {
            return;
        }
        let mut from = self.automation.own_load;
        if from.is_none() {
            // A load by hand on the deck waiting its turn is the next track.
            let state = self.engine_state();
            from = self.next_by_hand(deck, &state);
            if from.is_none() && self.mode() == Mode::AutoDj {
                self.stop_auto_mix(deck);
            } else {
                self.automation.loading_until = None;
                self.cancel_mixing();
            }
        }
        // Seen: the watch for loads by hand passes over it.
        let view = &self.decks[deck];
        self.automation.loads[deck] = (view.is_busy(), view.coming_track(), generation);
        self.await_load(deck, generation, from);
    }

    /// Sets `deck`'s channel as the mode wants a load, then waits for the
    /// track of the generation after `generation`.
    fn await_load(&mut self, deck: usize, generation: u64, from: Option<usize>) {
        let plan = auto::load_plan(self.mode());
        self.ready_channel(deck);
        self.automation.pending[deck] = plan.play.then_some(Pending {
            generation,
            asked: Instant::now(),
            automix: plan.automix,
            from,
        });
        log::info!(
            "automation: {} on deck {}",
            self.mode().name(),
            fades_control::deck_letter(deck)
        );
    }

    /// Fader down, bass killed and headphone cue, as the mode says.
    fn ready_channel(&mut self, deck: usize) {
        let plan = auto::load_plan(self.mode());
        if plan.mute {
            self.mix(Action::Volume { channel: deck }, 0.0);
        }
        if plan.kill_bass {
            let eq = Action::Eq {
                channel: deck,
                band: 0,
            };
            self.mix(eq, auto::EQ_KILL);
        }
        if plan.cue {
            for channel in 0..self.settings.deck_count.min(DECKS) {
                let on = if channel == deck { 1.0 } else { 0.0 };
                self.mix(Action::MonitorCue { channel }, on);
            }
        }
    }

    pub(crate) fn update_automation(&mut self, ctx: &eframe::egui::Context, state: &EngineState) {
        // A set playing holds the decks and the mixer: AUTO waits.
        if self.set_playing() {
            return;
        }
        let now = Instant::now();
        let dt = self
            .automation
            .last_frame
            .map_or(0.0, |t| now.duration_since(t).as_secs_f64());
        self.automation.last_frame = Some(now);
        let was_armed = std::mem::replace(&mut self.automation.armed, true);
        for request in self.browser.auto_button.take_requests() {
            self.automation_request(request);
        }
        self.watch_hand_loads(was_armed, state);
        self.find_missing_sections();
        self.note_used(state);
        self.start_loaded(now, state);
        self.drop_outdated(state);
        self.advance_mixing(dt, state);
        if self.mode() == Mode::AutoDj && self.automation.next_tick.is_none_or(|t| now >= t) {
            self.automation.next_tick = Some(now + Duration::from_secs_f64(auto::TICK_S));
            self.auto_dj_tick(now, state);
        }
        let busy = self.automation.mixing.is_some()
            || self.automation.pending.iter().any(Option::is_some)
            || self.mode() == Mode::AutoDj;
        if busy {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        self.feed_mix_marks(state);
        self.browser.auto_button.view = AutoView {
            mode: self.mode(),
            in_flight: self.mode() == Mode::AutoDj && self.mixing_soon(state),
        };
    }

    pub(super) fn automation_request(&mut self, request: AutoRequest) {
        match request {
            AutoRequest::Cycle => {
                self.settings.automation.mode = self.mode().next();
                self.cancel_mixing();
                self.apply_auto_mode();
            }
            AutoRequest::Choose(mode) => {
                self.settings.automation.mode = mode;
                if mode == Mode::Off {
                    self.cancel_mixing();
                }
                self.apply_auto_mode();
            }
            AutoRequest::CancelTransition => {
                if self.auto_in_flight(Instant::now()) {
                    self.call_off_transition();
                }
            }
        }
    }

    /// Any change of mode ends a transition in flight.
    fn apply_auto_mode(&mut self) {
        self.automation.loading_until = None;
        self.automation.next_tick = None;
        log::info!("automation mode: {}", self.mode().name());
    }

    /// Calls the transition off and puts the mixer back.
    fn cancel_mixing(&mut self) {
        self.automation.pending = [None; DECKS];
        if let Some(mixing) = self.automation.mixing.take() {
            log::info!("AutoMix transition called off");
            self.apply_steps(mixing.cancel());
        }
    }

    /// A track loaded by hand onto `deck` while the automatic mix runs:
    /// the transition is called off (the mixer put back) and Auto DJ hands
    /// over to Play + Cue.
    fn stop_auto_mix(&mut self, deck: usize) {
        self.cancel_mixing();
        self.automation.loading_until = None;
        if self.mode() == Mode::AutoDj {
            self.settings.automation.mode = Mode::PlayCue;
            self.apply_auto_mode();
            crate::toast::info(tr("Auto DJ stopped: manual load"));
        }
        log::info!(
            "automation: a load by hand on deck {} stops the automatic mix",
            fades_control::deck_letter(deck)
        );
    }

    /// Spots the loads the automation did not ask for (a drag, the
    /// library, a controller): they stop the automatic mix while it runs.
    fn watch_hand_loads(&mut self, armed: bool, state: &EngineState) {
        for deck in 0..DECKS {
            let view = &self.decks[deck];
            let seen = (
                view.is_busy(),
                view.coming_track(),
                state.decks[deck].generation,
            );
            let was = std::mem::replace(&mut self.automation.loads[deck], seen);
            let started = seen.0 && (seen.0, seen.1) != (was.0, was.1);
            if !started || !armed {
                continue;
            }
            let running = self.mode() == Mode::AutoDj
                || self.automation.mixing.is_some()
                || self.automation.pending.iter().any(Option::is_some);
            if !running {
                continue;
            }
            if let Some(from) = self.next_by_hand(deck, state) {
                self.automation.loading_until = None;
                self.cancel_mixing();
                self.await_load(deck, was.2, Some(from));
            } else {
                self.stop_auto_mix(deck);
            }
        }
    }

    /// Asks once per track for the section map of a deck's track that has
    /// none stored: it is found in the background (the browser looks once
    /// a session, whoever asks first).
    fn find_missing_sections(&mut self) {
        for deck in 0..DECKS {
            let view = &self.decks[deck];
            let Some(track) = view.track_id() else {
                continue;
            };
            let known = view.is_busy()
                || view.automatic.stale(Some(track))
                || view.automatic.cues.iter().any(track_sections::is_section);
            if !known && self.automation.asked.insert(track) {
                log::info!("automation: looking for the section map of track {track}");
                self.browser.find_section_map(track, &view.automatic.cues);
            }
        }
    }

    /// Sync and play the decks whose load arrived; an `AutoMix` load waits
    /// for its transition.
    fn start_loaded(&mut self, now: Instant, state: &EngineState) {
        for deck in 0..DECKS {
            let Some(p) = self.automation.pending[deck] else {
                continue;
            };
            let d = &state.decks[deck];
            if now.duration_since(p.asked) > LOAD_GIVE_UP {
                self.automation.pending[deck] = None;
                continue;
            }
            let arrived = d.loaded && d.generation != p.generation;
            if !arrived || now.duration_since(p.asked).as_secs_f64() < auto::PLAY_DELAY_S {
                continue;
            }
            self.automation.pending[deck] = None;
            if p.automix {
                self.begin_mixing(deck, p.from, state);
            } else {
                self.play_synced(deck);
            }
        }
    }

    fn play_synced(&mut self, deck: usize) {
        self.outbox
            .push(Command::Sync(SyncCommand::SetSync(deck, true)));
        self.outbox.push(Command::Deck(deck, DeckCommand::Play));
    }

    fn auto_dj_tick(&mut self, now: Instant, state: &EngineState) {
        if self.auto_in_flight(now) {
            return;
        }
        let tick = auto::tick(&self.deck_looks(state));
        let (from, to) = match tick {
            Tick::Wait(why) => return self.auto_why(why),
            Tick::Load { from, to } => (from, to),
            Tick::Plan { from, to } => {
                self.ready_channel(to);
                return self.begin_mixing(to, Some(from), state);
            }
        };
        let Some(track_id) = self.decks[from].track_id() else {
            return self.auto_why("the playing deck holds no library track".into());
        };
        let tempo = state.decks[from].effective_bpm();
        let ranked = self.browser.ranking_after(track_id, tempo);
        let mut excluded: HashSet<i64> = self.browser.played_tracks().clone();
        excluded.extend(
            self.decks
                .iter()
                .filter_map(crate::deck_view::DeckView::track_id),
        );
        let mut random = [0u8; 8];
        if let Err(e) = getrandom::fill(&mut random) {
            log::warn!("Auto DJ: no random number ({e}), picking the first");
        }
        let Some(next) = auto::pick(&ranked, &excluded, u64::from_le_bytes(random)) else {
            return self.auto_why("no result to load (the suggestions are empty)".into());
        };
        self.automation.loading_until = Some(now + LOAD_GIVE_UP);
        self.automation.picked[to] = Some(next);
        log::info!(
            "Auto DJ: {:.0} s remaining, loading track {next} on deck {}",
            state.decks[from].duration_s - state.decks[from].position_s,
            fades_control::deck_letter(to)
        );
        self.automation.own_load = Some(from);
        self.load_match(to, next, crate::stems::LoadAs::Primary);
        self.automation.own_load = None;
    }

    /// Whether the section map of `track` was asked for.
    #[cfg(test)]
    pub(crate) fn sections_asked(&self, track: i64) -> bool {
        self.automation.asked.contains(&track)
    }

    /// Why Auto DJ waits, logged once per change.
    fn auto_why(&mut self, why: String) {
        if self.automation.why != why {
            log::info!("Auto DJ: {why}");
            self.automation.why = why;
        }
    }
}

/// The master tempo, or 0 (the rules take 120) when there is none.
fn master_bpm(state: &EngineState) -> f64 {
    if state.sync.clock_bpm > 0.0 {
        state.sync.clock_bpm
    } else {
        state
            .sync
            .master
            .and_then(|m| state.decks[m].effective_bpm())
            .unwrap_or(0.0)
    }
}
