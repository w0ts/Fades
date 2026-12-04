//! The AUTO modes wired to the decks and the mixer: what every load does,
//! the `AutoMix` ramp, and Auto DJ's tick. The rules are in
//! `crate::automation`.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use fades_control::{Action, Trigger};
use fades_engine::{Command, DECKS, DeckCommand, EngineState, SyncCommand};

use crate::App;
use crate::automation::{self as auto, DeckLook, Mode, Ramp, RampStep, Tick};
use crate::browser::auto_button::{AutoRequest, AutoView};

/// How long a load may take before its play step is given up.
const LOAD_GIVE_UP: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy)]
struct Pending {
    generation: u64,
    asked: Instant,
    automix: bool,
}

/// The automation's state between frames.
#[derive(Debug, Default)]
pub(crate) struct Automation {
    /// Loads before the first frame (files given at start) are left alone.
    armed: bool,
    pending: [Option<Pending>; DECKS],
    ramp: Option<Ramp>,
    /// An Auto DJ transition is in flight until then.
    loading_until: Option<Instant>,
    next_tick: Option<Instant>,
    last_frame: Option<Instant>,
    why: String,
}

impl Automation {
    fn loading(&self, now: Instant) -> bool {
        self.loading_until.is_some_and(|t| now < t)
    }
}

impl App {
    fn mode(&self) -> Mode {
        self.settings.automation.mode
    }

    fn mix(&mut self, action: Action, value: f32) {
        self.mixer
            .apply(action, Trigger::Set(value), &mut self.outbox);
    }

    /// A load from the matches gets the mode: fader down, the bass killed for `AutoMix`,
    /// the headphone cue on this channel only, then sync and play.
    pub(crate) fn automation_on_load(&mut self, deck: usize, generation: u64) {
        if !self.automation.armed || deck >= DECKS {
            return;
        }
        let plan = auto::load_plan(self.mode());
        if plan.mute {
            self.mix(Action::Volume { channel: deck }, 0.0);
        }
        if plan.kill_bass {
            self.mix(
                Action::Eq {
                    channel: deck,
                    band: 0,
                },
                auto::EQ_KILL,
            );
        }
        if plan.cue {
            for channel in 0..self.settings.deck_count.min(DECKS) {
                let on = if channel == deck { 1.0 } else { 0.0 };
                self.mix(Action::MonitorCue { channel }, on);
            }
        }
        self.automation.pending[deck] = plan.play.then_some(Pending {
            generation,
            asked: Instant::now(),
            automix: plan.automix,
        });
        log::info!(
            "automation: {} on deck {}",
            self.mode().name(),
            fades_control::deck_letter(deck)
        );
    }

    pub(crate) fn update_automation(&mut self, ctx: &eframe::egui::Context, state: &EngineState) {
        let now = Instant::now();
        let dt = self
            .automation
            .last_frame
            .map_or(0.0, |t| now.duration_since(t).as_secs_f64());
        self.automation.last_frame = Some(now);
        self.automation.armed = true;
        for request in self.browser.auto_button.take_requests() {
            self.automation_request(request);
        }
        self.start_loaded(now, state);
        self.advance_ramp(dt, state);
        if self.mode() == Mode::AutoDj && self.automation.next_tick.is_none_or(|t| now >= t) {
            self.automation.next_tick = Some(now + Duration::from_secs_f64(auto::TICK_S));
            self.auto_dj_tick(now, state);
        }
        let busy = self.automation.ramp.is_some()
            || self.automation.pending.iter().any(Option::is_some)
            || self.mode() == Mode::AutoDj;
        if busy {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        self.browser.auto_button.view = AutoView {
            mode: self.mode(),
            in_flight: self.mode() == Mode::AutoDj && self.automation.loading(now),
        };
    }

    pub(super) fn automation_request(&mut self, request: AutoRequest) {
        match request {
            AutoRequest::Cycle => {
                self.settings.automation.mode = self.mode().next();
                self.cancel_ramp();
                self.apply_auto_mode();
            }
            AutoRequest::Choose(mode) => {
                self.settings.automation.mode = mode;
                if mode == Mode::Off {
                    self.cancel_ramp();
                }
                self.apply_auto_mode();
            }
            AutoRequest::CancelTransition => {
                if self.automation.loading(Instant::now()) {
                    self.automation.loading_until = None;
                    self.cancel_ramp();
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

    fn cancel_ramp(&mut self) {
        self.automation.ramp = None;
        self.automation.pending = [None; DECKS];
    }

    /// Sync and play the decks whose load arrived.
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
                self.start_at_fade_in(deck);
            }
            self.outbox
                .push(Command::Sync(SyncCommand::SetSync(deck, true)));
            self.outbox.push(Command::Deck(deck, DeckCommand::Play));
            if p.automix {
                let bars = self.settings.automation.ramp_bars;
                self.automation.ramp = Some(Ramp::start(deck, master_bpm(state), bars));
                log::info!("AutoMix phase 1: deck {}", fades_control::deck_letter(deck));
            }
        }
    }

    /// A track mixed in starts at its fade in point, when it has one.
    fn start_at_fade_in(&mut self, deck: usize) {
        let fade_in = self.decks[deck].cues().and_then(|l| {
            auto::first_of(
                fades_library::CuePoint::FADE_IN,
                l.cues().map(|c| (c.kind, c.start_s)),
            )
        });
        if let Some(start_s) = fade_in {
            let point = fades_engine::HotcuePoint {
                start_s,
                kind: fades_engine::CueKind::Cue,
                loop_s: None,
            };
            self.outbox
                .push(Command::Deck(deck, DeckCommand::JumpToCue(point)));
        }
    }

    fn advance_ramp(&mut self, dt: f64, state: &EngineState) {
        let Some(ramp) = &mut self.automation.ramp else {
            return;
        };
        let playing: [bool; DECKS] = std::array::from_fn(|d| state.decks[d].playing);
        let faders = self.mixer.status().fader;
        let steps = ramp.advance(dt, &playing, &faders);
        if ramp.finished() {
            self.automation.ramp = None;
            log::info!("AutoMix transition complete");
        }
        for step in steps {
            match step {
                RampStep::Fader(d, v) => self.mix(Action::Volume { channel: d }, v),
                RampStep::BassEq(d, v) => self.mix(
                    Action::Eq {
                        channel: d,
                        band: 0,
                    },
                    v,
                ),
                RampStep::Stop(d) => self.outbox.push(Command::Deck(d, DeckCommand::Pause)),
            }
        }
    }

    fn deck_looks(&self, state: &EngineState) -> Vec<DeckLook> {
        let faders = self.mixer.status().fader;
        (0..self.settings.deck_count.min(DECKS))
            .map(|d| {
                let view = &self.decks[d];
                let s = &state.decks[d];
                let all = || {
                    view.cues()
                        .into_iter()
                        .flat_map(|l| l.cues().map(|c| (c.kind, c.start_s, c.hotcue.is_some())))
                };
                let hotcues = all().filter(|c| c.2).map(|(kind, start, _)| (kind, start));
                let fade_out = auto::first_of(
                    fades_library::CuePoint::FADE_OUT,
                    all().map(|(kind, start, _)| (kind, start)),
                );
                DeckLook {
                    usable: !view.live && view.sample_deck.is_none(),
                    playing: s.playing,
                    fader: faders[d],
                    length_s: if s.loaded { s.duration_s } else { 0.0 },
                    position_s: s.position_s,
                    last_cue_s: auto::last_hotcue_s(hotcues),
                    fade_out_s: fade_out,
                }
            })
            .collect()
    }

    fn auto_dj_tick(&mut self, now: Instant, state: &EngineState) {
        if self.automation.loading(now) {
            return;
        }
        let bars = self.settings.automation.ramp_bars;
        let tick = auto::tick(&self.deck_looks(state), master_bpm(state), bars);
        let (from, to) = match tick {
            Tick::Wait(why) => return self.auto_why(why),
            Tick::Load { from, to } => (from, to),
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
        let lock = auto::transition_s(master_bpm(state), bars) + auto::UNLOCK_EXTRA_S;
        self.automation.loading_until = Some(now + Duration::from_secs_f64(lock));
        log::info!(
            "Auto DJ: {:.0} s remaining, loading track {next} on deck {}",
            state.decks[from].duration_s - state.decks[from].position_s,
            fades_control::deck_letter(to)
        );
        self.load_match(to, next, crate::stems::LoadAs::Primary);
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
