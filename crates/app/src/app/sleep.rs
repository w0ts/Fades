//! Idle sleep, the app's side (the rule is `idle_sleep`): what the app does
//! when it goes to sleep, while it sleeps and when it wakes.
//!
//! Asleep: the audio streams are closed on the audio device's worker (the
//! channel workers have no callback to wait for and stay parked), the
//! background queues take no new work, the Fades Sync node stops, and the
//! frame is a quiet screen that repaints once a second ([`HEARTBEAT`]); no
//! deck, meter or waveform is drawn or animated. Any input wakes the app in
//! the same frame: the full screen runs at once, the streams open again on
//! the worker, and what the person did is not lost: a key or a controller's
//! message is carried out by that frame (the commands wait in the engine's
//! queue until the audio is back), and the pointer's press is replayed to the
//! screen the frame builds, which could not be hit while it slept.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::{self, Context, Ui};
use fades_engine::EngineState;

use crate::App;
use crate::audio_watch::{Done, Origin};
use crate::i18n::tr;
use crate::idle_sleep::{HEARTBEAT, Inputs, Machine, POWER_CHECK, Step, Wake};
use crate::power_source;
use crate::toolkit::{Space, text};

pub(crate) type Events = Vec<(
    String,
    fades_control::InputEvent,
    crate::controls::direct::Routed,
)>;

/// Where the audio streams stand across a sleep.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Streams {
    Open,
    /// Closed for the sleep.
    Closed,
    /// The wake wants them open again, as soon as the worker is free.
    ReopenDue,
}

/// The idle rule's state and what the wiring keeps between frames.
#[derive(Debug)]
pub(crate) struct Idle {
    machine: Machine,
    /// When the person last touched the app.
    pub(crate) last_input: Instant,
    /// The clock the rule reads is the system's plus this (the tests move
    /// it; it is zero otherwise).
    pub(crate) skew: Duration,
    /// Where the power source is read.
    pub(crate) power: power_source::Source,
    power_read: Option<(Instant, bool)>,
    /// What a controller sent while the app slept: the first frame after
    /// the wake carries it out.
    stashed: Events,
    /// Files a later start of Fades handed over while the app slept.
    handed: Vec<PathBuf>,
    /// The pointer events of the frame that woke the app, replayed to the
    /// next frame (`replay`).
    replay: Vec<egui::Event>,
    streams: Streams,
    /// The Fades Sync node stopped (it needs its beats to stop).
    sync_paused: bool,
    /// A sync round ended while asleep with changes for the library.
    library_changed: bool,
}

impl Idle {
    pub(crate) fn new(power: power_source::Source) -> Self {
        Self {
            machine: Machine::default(),
            last_input: Instant::now(),
            skew: Duration::ZERO,
            power,
            power_read: None,
            stashed: Vec::new(),
            handed: Vec::new(),
            replay: Vec::new(),
            streams: Streams::Open,
            sync_paused: false,
            library_changed: false,
        }
    }

    pub(crate) fn asleep(&self) -> bool {
        self.machine.asleep()
    }

    fn now(&self) -> Instant {
        Instant::now() + self.skew
    }

    /// Whether the device runs on battery; read at most every
    /// [`POWER_CHECK`].
    fn on_battery(&mut self, now: Instant) -> bool {
        if let Some((at, answer)) = self.power_read
            && now.saturating_duration_since(at) < POWER_CHECK
        {
            return answer;
        }
        let answer = (self.power)();
        self.power_read = Some((now, answer));
        answer
    }

    /// How long since the person last touched the app.
    pub(crate) fn untouched(&self) -> Duration {
        self.now().saturating_duration_since(self.last_input)
    }

    /// A controller sent something.
    pub(crate) fn touch(&mut self) {
        self.last_input = self.now();
    }

    /// The streams were closed for the sleep (the tests have no device).
    #[cfg(test)]
    pub(crate) fn pretend_closed(&mut self) {
        self.streams = Streams::Closed;
    }

    /// Whether the streams are open, or none was closed.
    #[cfg(test)]
    pub(crate) fn streams_open(&self) -> bool {
        self.streams == Streams::Open
    }

    /// Whether the Fades Sync node was told to stop.
    #[cfg(test)]
    pub(crate) fn sync_paused(&self) -> bool {
        self.sync_paused
    }

    /// The tests let time pass.
    #[cfg(test)]
    pub(crate) fn advance(&mut self, by: Duration) {
        self.skew += by;
    }

    /// Controller messages the sleep kept, for the first frame awake.
    pub(crate) fn take_stashed(&mut self) -> Events {
        std::mem::take(&mut self.stashed)
    }

    /// Files handed over while asleep.
    pub(crate) fn take_handed(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.handed)
    }

    /// The pointer events to put in front of the next frame's input.
    pub(crate) fn take_replay(&mut self) -> Vec<egui::Event> {
        std::mem::take(&mut self.replay)
    }
}

/// Whether anything is playing or running that is heard or that a person
/// started: a deck, the preview, a sample deck, the loop recorder, the drum
/// machine. (What is only a tail is the output level's to judge.)
pub(crate) fn sound_playing(state: &EngineState) -> bool {
    use fades_engine::loop_recorder::State;
    let timecode = |d: usize| state.timecode.get(d).and_then(Option::as_ref);
    state
        .decks
        .iter()
        .enumerate()
        .any(|(d, deck)| crate::timecode::counts_as_playing(deck.playing, timecode(d)))
        || state.preview.playing
        || state.sample_deck.iter().flatten().any(|s| s.playing)
        || matches!(
            state.loop_recorder.state,
            State::Playing | State::Recording | State::Overdubbing
        )
        || state.fx.units.iter().any(|u| u.pattern.step.is_some())
}

/// The pointer's events: what a press on a screen that is not there yet
/// needs to be given again.
fn pointer_events(events: &[egui::Event]) -> Vec<egui::Event> {
    events
        .iter()
        .filter(|e| {
            matches!(
                e,
                egui::Event::PointerMoved(_)
                    | egui::Event::PointerButton { .. }
                    | egui::Event::Touch { .. }
            )
        })
        .cloned()
        .collect()
}

impl App {
    /// Paces the background work (`background_pace`): one track at a time
    /// while sound plays or a Performance test runs, and for a few seconds
    /// after.
    pub(crate) fn pace_background(&mut self, state: &EngineState) {
        let now = Instant::now();
        let playing = sound_playing(state) || self.device_test.running();
        if playing {
            self.last_sound = Some(now);
        }
        self.browser
            .pace_background(crate::background_pace::paced(playing, self.last_sound, now));
    }

    /// The first step of a frame. Takes note of the input, asks the rule,
    /// sleeps or wakes as it says. `true`: the app sleeps and the quiet
    /// screen was drawn, so the frame ends here.
    pub(crate) fn idle_gate(&mut self, ui: &mut Ui) -> bool {
        let ctx = ui.ctx().clone();
        let now = self.idle.now();
        let events = ctx.input(|i| i.events.clone());
        if !events.is_empty() {
            self.idle.last_input = now;
        }
        if self.idle.asleep() {
            self.listen_while_asleep(now);
        }
        let on_battery = self.idle.on_battery(now);
        let looking = on_battery || self.idle.asleep();
        let state = looking.then(|| self.engine_state());
        let inputs = Inputs {
            now,
            // A Performance test plays decks of its own that no player sees;
            // a transfer under way would stop with the sync node.
            playing: state.as_ref().is_some_and(sound_playing)
                || self.device_test.running()
                || self.transferring(),
            peak: state.as_ref().map_or([0.0; 2], |s| s.mixer.master_peak),
            last_input: self.idle.last_input,
            on_battery,
            recording: self.recorder.recording(),
        };
        match self.idle.machine.decide(&inputs) {
            Step::Stay => {}
            Step::Sleep { stop_recording } => self.fall_asleep(&ctx, now, stop_recording),
            Step::Wake(why) => self.wake_up(&ctx, why, &events),
        }
        if !self.idle.asleep() {
            return false;
        }
        self.sleeping_frame(ui);
        true
    }

    /// Music on its way to this device: a Wi-Fi send pulled, or a sync
    /// moving files.
    pub(crate) fn transferring(&self) -> bool {
        self.wifi.borrow().pulling() || self.sync.borrow().transferring()
    }

    /// What can wake the app that is not an event of the window: a
    /// controller, a file another start of Fades handed over, a signal to
    /// quit. Each counts as input.
    fn listen_while_asleep(&mut self, now: Instant) {
        if let Some(controls) = &mut self.controls {
            let sent = controls.take_device_events();
            if !sent.is_empty() {
                self.idle.stashed.extend(sent);
                self.idle.last_input = now;
            }
        }
        let handed = self
            .wakes
            .as_ref()
            .map_or_default(crate::single_instance::Wakes::take);
        if !handed.is_empty() {
            self.idle.handed.extend(handed);
            self.idle.last_input = now;
        }
        if self.stop.received() {
            self.idle.last_input = now;
        }
    }

    fn fall_asleep(&mut self, ctx: &Context, now: Instant, stop_recording: bool) {
        if stop_recording && self.recorder.recording() {
            // Silence for five minutes ends the recording as if the person
            // stopped it: the file is finished and listed.
            self.finish_recording();
            self.flush();
        }
        if !self.close_audio() {
            // The device's worker is busy: try again at the next frame.
            return;
        }
        log::info!("sleeping: nothing played or touched for 5 minutes, on battery");
        self.idle.machine.enter(now);
        self.idle.sync_paused = false;
        self.browser.hold_background(true);
        self.watchdog.frame.heartbeat().set_asleep(true);
        self.watchdog.gap.rest();
        #[cfg(target_os = "ios")]
        crate::memory::set_log_quiet(true);
        // The screen is let go of: nothing plays.
        self.keep_awake
            .update(self.settings.keep_screen_awake, false);
        ctx.request_repaint_after(HEARTBEAT);
    }

    /// Closes the audio streams on the device's worker. `false`: the worker
    /// is busy and nothing was done.
    fn close_audio(&mut self) -> bool {
        let Ok(engine) = &mut self.engine else {
            return true;
        };
        if self.audio_device.worker.busy() {
            return false;
        }
        let Some(job) = engine.begin_close() else {
            return true;
        };
        let sent = self
            .audio_device
            .worker
            .submit("closing the audio stream", move || {
                job.run();
                Done::Slept
            });
        if !sent {
            // The streams were handed to the job that was dropped with the
            // refusal: they are closed all the same.
            log::error!("cannot hand the close to the audio device's thread");
        }
        self.idle.streams = Streams::Closed;
        true
    }

    fn wake_up(&mut self, ctx: &Context, why: Wake, events: &[egui::Event]) {
        log::info!("waking: {why:?}");
        self.idle.machine.leave();
        if self.idle.streams == Streams::Closed {
            self.idle.streams = Streams::ReopenDue;
        }
        self.idle.replay = pointer_events(events);
        self.browser.hold_background(false);
        self.watchdog.frame.heartbeat().set_asleep(false);
        #[cfg(target_os = "ios")]
        crate::memory::set_log_quiet(false);
        if std::mem::take(&mut self.idle.library_changed) {
            self.browser.refresh();
        }
        // The node starts again with the first tick (`SyncHost::tick`).
        self.idle.sync_paused = false;
        // The replay needs a frame of the screen as it is now.
        ctx.request_repaint();
    }

    /// Every frame, from the audio watch: opens the streams again after a
    /// wake, once the worker is free.
    pub(crate) fn wake_audio(&mut self) {
        if self.idle.streams != Streams::ReopenDue || self.audio_device.worker.busy() {
            return;
        }
        self.idle.streams = Streams::Open;
        self.reopen_audio(Origin::Watch);
    }

    /// The quiet screen, and the beat's work: the device's worker, the
    /// network's pause.
    fn sleeping_frame(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        ctx.request_repaint_after(HEARTBEAT);
        if let Some(done) = self.audio_device.worker.poll() {
            self.audio_answer(done);
        }
        if !self.idle.sync_paused
            && let Some(outcome) = self.sync.borrow_mut().pause()
        {
            self.idle.sync_paused = true;
            self.idle.library_changed |= outcome.library_changed;
        }
        self.keep_awake
            .update(self.settings.keep_screen_awake, false);
        egui::CentralPanel::default().show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.33);
                if let Some(logo) = sleep_logo(ui.ctx()) {
                    ui.add(egui::Image::new(&logo).fit_to_exact_size(egui::Vec2::splat(LOGO_SIDE)));
                    ui.add_space(Space::L);
                }
                text::section_title(ui, tr("Sleeping"));
            });
        });
    }
}

/// The side of the logo on the sleeping screen, in points.
const LOGO_SIDE: f32 = 96.0;

/// The logo as a texture, made once and kept in the context.
fn sleep_logo(ctx: &Context) -> Option<egui::TextureHandle> {
    let id = egui::Id::unique("sleep logo");
    if let Some(texture) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return Some(texture);
    }
    let px = 256;
    let image = crate::icon::logo_rgba(px)?;
    let size = [px as usize, px as usize];
    let texture = ctx.load_texture(
        "sleep-logo",
        egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw()),
        egui::TextureOptions::LINEAR,
    );
    ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
    Some(texture)
}
