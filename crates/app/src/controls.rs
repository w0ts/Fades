use crate::toolkit::text;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};

use eframe::egui::{self, Ui};
use fades_control::controller::{self, Controller};
use fades_control::display::Frame;
use fades_control::feedback::{
    BrowserFeedback, Feedback, HotcueKind, MixerKnobs, STEMS, StemFeedback,
};
use fades_control::{Action, Input, InputEvent, Learn, Mapping, MappingSet, Trigger, midi};
use fades_engine::{CueKind, DECKS, EngineState, FxMode};

use crate::i18n::tr;
use crate::keys;

mod calibrate;
mod config;
pub(crate) mod copies;
pub(crate) mod direct;
mod leds;
mod list;
mod manager;
mod profiles;
mod screen;
mod scripts;
pub(crate) mod sync;
mod tables;

pub(crate) fn mappings_path() -> PathBuf {
    if let Some(path) = fades_formats::env::var_os("FADES_MAPPINGS") {
        return PathBuf::from(path);
    }
    let path = crate::dirs::data().join("mappings.json");
    #[cfg(target_os = "ios")]
    seed_defaults(&path);
    path
}

/// The mappings the iOS app starts with (the author's keyboard and Kontrol
/// S4 MK2 mappings): written once, when the mappings file is missing or has
/// no mappings in it, never over the user's own.
#[cfg(target_os = "ios")]
const DEFAULT_MAPPINGS: &str = include_str!("../assets/default-mappings.json");

#[cfg(target_os = "ios")]
fn seed_defaults(path: &std::path::Path) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let has_mappings = std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .and_then(|json| {
                json.get("mappings")
                    .and_then(|m| m.as_array().map(|a| !a.is_empty()))
            })
            .unwrap_or(false);
        if has_mappings {
            return;
        }
        if let Some(dir) = path.parent()
            && let Err(e) = std::fs::create_dir_all(dir)
        {
            log::warn!("default mappings: cannot make {}: {e}", dir.display());
            return;
        }
        match std::fs::write(path, DEFAULT_MAPPINGS) {
            Ok(()) => log::warn!("default mappings: written to {}", path.display()),
            Err(e) => log::warn!("default mappings: cannot write {}: {e}", path.display()),
        }
    });
}

pub struct Controls {
    pub set: MappingSet,
    path: PathBuf,
    ports: Vec<midi::Port>,
    devices: Vec<Box<dyn Controller>>,
    merged: Vec<bool>,
    /// Where the controllers' threads send their events: the direct
    /// path's router, or (detached, in tests) straight to `raw`.
    tx: Sender<(String, InputEvent)>,
    /// The controllers' events when no router runs (tests).
    raw: Option<Receiver<(String, InputEvent)>>,
    /// The events the router passed on, with what it did with each.
    #[cfg(test)]
    routed: Sender<(String, InputEvent, direct::Routed)>,
    rx: Receiver<(String, InputEvent, direct::Routed)>,
    /// The controllers' direct path to the engine.
    pub(crate) direct: direct::Direct,
    pub learn: Option<Learn>,
    /// Learn mode: a learn started from the controls on screen.
    screen_learn: Option<fades_control::screen_learn::Session>,
    message: Option<String>,
    manager: manager::Manager,
    clock: Option<crate::midi_clock::ClockHandlers>,
    sources: std::collections::HashMap<String, fades_control::relative::Source>,
    leds: Vec<leds::Led>,
    pulses: fades_control::output::Pulses,
    learn_output: bool,
    shown: Feedback,
    /// The deck whose stems each mixer channel's knobs set, as last shown.
    stem_decks: [Option<usize>; DECKS],
    set_since: Vec<(Action, f32)>,
    repeat_at: std::time::Instant,
    ports_checked: std::time::Instant,
    /// The system's MIDI ports as last listed.
    system_ports: SystemPorts,
    /// Lists them off the UI thread: that can wait for seconds while a
    /// device is plugged in or out.
    port_scan: crate::audio_watch::Worker<SystemPorts>,
    audio_offer: Option<fades_control::profile::Audio>,
    dropouts: fades_control::feedback::DropoutWatch,
    seen_inputs: Vec<String>,
    profiles: Vec<fades_control::profile::Profile>,
    cards_offered: Vec<&'static str>,
    calibration: Option<calibrate::Calibration>,
    calibration_outcome: Option<calibrate::Outcome>,
    calibration_device: Option<&'static str>,
    dialog: crate::dialog::Then<Controls>,
    /// Whether the system's MIDI ports are used (not in tests).
    system_midi: bool,
    /// The mapping scripts: compiled, with their state and timers.
    scripts: fades_control::script::Host,
    /// When the controls started: the scripts' clock.
    script_clock: std::time::Instant,
    /// Where each script last ran: its source, and whether that is a
    /// native controller (for its timers).
    script_sources: std::collections::HashMap<fades_control::script::ScriptKey, (String, bool)>,
    /// The MIDI messages scripts sent, by port, for the tests.
    #[cfg(test)]
    pub script_midi_sent: Vec<(String, Vec<u8>)>,
    /// Time added to the scripts' clock, for the tests' timers.
    #[cfg(test)]
    script_skew_ms: u64,
}

impl Controls {
    pub fn open(ctx: &egui::Context, clock: crate::midi_clock::ClockHandlers) -> Self {
        let path = mappings_path();
        let set = match MappingSet::load(&path) {
            Ok((set, skipped)) => {
                if skipped > 0 {
                    log::warn!("mappings: skipped {skipped} unreadable entries");
                    crate::prefs::keep_backup(&path);
                }
                set
            }
            Err(e) => {
                if path.exists() {
                    log::warn!("mappings: cannot read {}: {e}", path.display());
                    crate::prefs::keep_backup(&path);
                }
                MappingSet {
                    mappings: MappingSet::default_keyboard(),
                    midi_inputs: Vec::new(),
                    ..MappingSet::default()
                }
            }
        };
        let (tx, raw) = mpsc::channel();
        let (routed, rx) = mpsc::channel();
        let direct = direct::Direct::default();
        let wake = ctx.clone();
        #[cfg(test)]
        let kept = routed.clone();
        direct
            .router
            .spawn(raw, routed, Box::new(move || wake.request_repaint()));
        let mut controls = Self {
            set,
            path,
            ports: Vec::new(),
            devices: Vec::new(),
            merged: Vec::new(),
            tx,
            raw: None,
            #[cfg(test)]
            routed: kept,
            rx,
            direct,
            learn: None,
            screen_learn: None,
            message: None,
            manager: manager::Manager::default(),
            clock: Some(clock),
            sources: std::collections::HashMap::new(),
            leds: Vec::new(),
            pulses: fades_control::output::Pulses::default(),
            learn_output: false,
            shown: Feedback::default(),
            stem_decks: [None; DECKS],
            set_since: Vec::new(),
            repeat_at: std::time::Instant::now(),
            ports_checked: std::time::Instant::now(),
            system_ports: SystemPorts::list(),
            port_scan: crate::audio_watch::Worker::new("midi-controls"),
            audio_offer: None,
            dropouts: fades_control::feedback::DropoutWatch::default(),
            seen_inputs: Vec::new(),
            profiles: fades_control::profile::all(),
            cards_offered: Vec::new(),
            calibration: None,
            calibration_outcome: None,
            calibration_device: None,
            dialog: crate::dialog::Then::new("controls"),
            system_midi: true,
            scripts: fades_control::script::Host::default(),
            script_clock: std::time::Instant::now(),
            script_sources: std::collections::HashMap::new(),
            #[cfg(test)]
            script_midi_sent: Vec::new(),
            #[cfg(test)]
            script_skew_ms: 0,
        };
        controls.read_old_natives();
        let (user, errors) = fades_control::profile::read_dir(&profiles::user_dir());
        controls.profiles = fades_control::profile::with_user(user);
        if !errors.is_empty() {
            controls.message = Some(format!("Cannot read profiles: {}", errors.join("; ")));
        }
        for name in controls.set.midi_inputs.clone() {
            controls.connect(&name, ctx);
        }
        for name in controls.set.midi_outputs.clone() {
            controls.connect_output(&name);
        }
        controls.watch_devices(ctx);
        controls.hold_listed_natives();
        // After the drivers start: a native controller's stock rows come
        // from its driver.
        controls.refresh_stock_tables();
        controls
    }

    /// What the controllers were last shown.
    #[cfg(test)]
    pub fn shown(&self) -> &Feedback {
        &self.shown
    }

    #[cfg(test)]
    pub fn detached() -> Self {
        Self::detached_with(MappingSet {
            mappings: MappingSet::default_keyboard(),
            midi_inputs: Vec::new(),
            ..MappingSet::default()
        })
    }

    /// Controls on a saved setup, without ports, drivers or files.
    #[cfg(test)]
    pub fn detached_with(set: MappingSet) -> Self {
        let (tx, raw) = mpsc::channel();
        let (routed, rx) = mpsc::channel();
        let mut controls = Self {
            set,
            path: PathBuf::new(),
            ports: Vec::new(),
            devices: Vec::new(),
            merged: Vec::new(),
            tx,
            raw: Some(raw),
            routed,
            rx,
            direct: direct::Direct::default(),
            learn: None,
            screen_learn: None,
            message: None,
            manager: manager::Manager::default(),
            clock: None,
            sources: std::collections::HashMap::new(),
            leds: Vec::new(),
            pulses: fades_control::output::Pulses::default(),
            learn_output: false,
            shown: Feedback::default(),
            stem_decks: [None; DECKS],
            set_since: Vec::new(),
            repeat_at: std::time::Instant::now(),
            ports_checked: std::time::Instant::now(),
            system_ports: SystemPorts::default(),
            port_scan: crate::audio_watch::Worker::new("midi-controls"),
            audio_offer: None,
            dropouts: fades_control::feedback::DropoutWatch::default(),
            seen_inputs: Vec::new(),
            profiles: fades_control::profile::all(),
            cards_offered: Vec::new(),
            calibration: None,
            calibration_outcome: None,
            calibration_device: None,
            dialog: crate::dialog::Then::new("controls"),
            system_midi: false,
            scripts: fades_control::script::Host::default(),
            script_clock: std::time::Instant::now(),
            script_sources: std::collections::HashMap::new(),
            script_midi_sent: Vec::new(),
            script_skew_ms: 0,
        };
        controls.read_old_natives();
        controls
    }

    /// Adds a native controller's driver, for the app's tests.
    #[cfg(test)]
    pub fn plug(&mut self, device: Box<dyn Controller>) {
        self.devices.push(device);
        self.merged.push(false);
        self.hold_listed_natives();
    }

    /// The MIDI inputs of the system as last listed (none in tests).
    fn input_ports(&self) -> Vec<String> {
        self.system_ports.inputs.clone()
    }

    /// The MIDI outputs of the system as last listed (none in tests).
    pub(crate) fn output_ports(&self) -> Vec<String> {
        self.system_ports.outputs.clone()
    }

    fn watch_devices(&mut self, ctx: &egui::Context) {
        for model in controller::models() {
            let wake = ctx.clone();
            match (model.start)(self.tx.clone(), Box::new(move || wake.request_repaint())) {
                Ok(device) => {
                    self.devices.push(device);
                    self.merged.push(false);
                }
                Err(e) => self.message = Some(format!("{}: {e}", model.name)),
            }
        }
    }

    fn merge_default_mappings(&mut self) {
        let mut changed = false;
        let fresh: Vec<usize> = (0..self.devices.len())
            .filter(|&i| !self.merged[i] && self.devices[i].connected())
            .collect();
        for i in fresh {
            self.merged[i] = true;
            let name = self.devices[i].name();
            // In the list now: rows that named no controller may be its.
            changed |= self.set.own_native_rows();
            changed |= self.refresh_native_stock(name);
            let device = &self.devices[i];
            let mine = |m: &Mapping| m.is_for(Some(name));
            for mapping in self.set.mappings.iter_mut().filter(|m| mine(m)) {
                if let Some(new) = device.upgrade_mapping(mapping) {
                    *mapping = new;
                    changed = true;
                }
            }
            let missing: Vec<_> = device
                .default_mappings()
                .into_iter()
                .filter(|d| {
                    let mut rows = self.set.mappings.iter();
                    !rows.any(|m| m.input == d.input && mine(m))
                })
                .map(|mut d| {
                    d.native = Some(name.to_owned());
                    d
                })
                .collect();
            changed |= !missing.is_empty();
            self.set.mappings.extend(missing);
        }
        if changed {
            self.save();
        }
    }

    fn screen_device(&self) -> Option<&dyn Controller> {
        self.devices
            .iter()
            .find(|d| d.screens().is_some())
            .map(AsRef::as_ref)
    }

    /// The pair of decks a connected controller's layer buttons point its
    /// two sides at (the S4's Deck A/C and B/D buttons).
    pub fn layer_pair(&self) -> Option<[usize; 2]> {
        self.devices
            .iter()
            .filter(|d| d.connected())
            .find_map(|d| d.deck_layers())
    }

    pub fn held_stem(&self, deck: usize) -> Option<usize> {
        self.screen_device()?.held_stem(deck)
    }

    pub fn held_slot(&self, deck: usize) -> Option<(usize, bool)> {
        self.screen_device()?.held_slot(deck)
    }

    pub fn screens(&self) -> Option<((usize, usize), Vec<usize>)> {
        let device = self.screen_device()?;
        let screens = device.screens()?;
        if !screens.connected() {
            return None;
        }
        let decks = device
            .screen_decks()
            .map_or_else(|| (0..screens.count()).collect(), |l| l.to_vec());
        Some((screens.size(), decks))
    }

    pub fn motor_decks(&self) -> [bool; DECKS] {
        let mut decks = [false; DECKS];
        let layers = self
            .devices
            .iter()
            .filter(|d| d.connected() && d.motor_jogs())
            .filter_map(|d| d.deck_layers());
        for deck in layers.flatten() {
            if let Some(d) = decks.get_mut(deck) {
                *d = true;
            }
        }
        decks
    }

    /// Whether a connected controller sets the main level of `output`, the
    /// audio device playing, with its own MAIN knob.
    pub fn hardware_main(&self, output: &str) -> bool {
        let native = self
            .devices
            .iter()
            .any(|d| d.connected() && d.hardware_main() && plays_through(output, d.name()));
        native
            || self.set.mappings.iter().any(|m| {
                m.action == Action::HardwareMasterVolume
                    && m.port.as_deref().is_some_and(|port| {
                        self.ports.iter().any(|p| p.name == port) && plays_through(output, port)
                    })
            })
    }

    /// What the pads of each deck do on the connected controllers that
    /// change their pads with mode buttons.
    /// `picked` shows another mode than the controller's on a deck.
    pub fn pad_panels(&self, picked: [Option<usize>; DECKS]) -> [Option<PadPanel>; DECKS] {
        let mut panels: [Option<PadPanel>; DECKS] = std::array::from_fn(|_| None);
        for device in &self.set.devices {
            let Some(port) = device.in_port.as_deref() else {
                continue;
            };
            let modes = self
                .profiles
                .iter()
                .find(|p| p.name() == device.name)
                .and_then(|p| p.pad_modes.as_ref());
            let Some(modes) = modes.filter(|_| self.ports.iter().any(|p| p.name == port)) else {
                continue;
            };
            let modifiers = self.sources.get(port).map_or_default(|s| s.modifiers);
            for side in 0..modes.channels.len() {
                let Some(panel) = modes.panel(side, &modifiers, &self.set.mappings, port) else {
                    continue;
                };
                let Some(slot) = panel.deck().and_then(|d| panels.get_mut(d)) else {
                    continue;
                };
                if slot.is_some() {
                    continue;
                }
                let deck_mode = panel.mode;
                let panel = panel
                    .deck()
                    .and_then(|d| picked.get(d).copied().flatten())
                    .and_then(|m| modes.pads(side, m, &self.set.mappings, port))
                    .unwrap_or(panel);
                let lit = panel.pads.map(|a| {
                    a.and_then(|a| fades_control::output::value(a, &self.shown, &modifiers))
                        .is_some_and(lit)
                });
                *slot = Some(PadPanel {
                    names: modes.names.clone(),
                    mode: panel.mode,
                    controller_mode: deck_mode,
                    pads: panel.pads,
                    lit,
                });
            }
        }
        panels
    }

    /// Per deck, what the pads of a controller with pad modes of its own
    /// show on it, while it is plugged in (as for [`Self::pad_mode`]).
    pub fn controller_pads(&self) -> [Option<fades_control::pad_modes::ControllerPads>; DECKS] {
        std::array::from_fn(|d| {
            self.devices
                .iter()
                .filter(|device| device.connected())
                .find_map(|device| device.controller_pads(d))
        })
    }

    /// The deck whose stems each mixer channel's knobs set, with `shown` on
    /// screen.
    fn stem_decks(&self, shown: &Feedback) -> [Option<usize>; DECKS] {
        std::array::from_fn(|channel| {
            fades_control::stem_knobs::stem_deck(channel, shown, self.stem_knobs(channel))
        })
    }

    /// Whether a controller has `deck`'s mixer knobs set to its stems.
    pub fn stem_knobs(&self, deck: usize) -> bool {
        self.devices.iter().any(|d| d.stem_knobs(deck))
    }

    /// Per deck, the pad mode of a controller with pad modes of its own,
    /// while it is plugged in: a driver waiting for its controller has no
    /// say over the deck's mode (the one the User picked stays).
    pub fn pad_mode(&self, deck: usize) -> Option<fades_control::pad_modes::PadMode> {
        self.devices
            .iter()
            .filter(|device| device.connected())
            .find_map(|device| device.pad_mode(deck))
    }

    /// Puts the pads of every controller with pad modes of its own in
    /// `mode` on `deck`.
    pub fn set_pad_mode(&mut self, deck: usize, mode: fades_control::pad_modes::PadMode) {
        for device in &mut self.devices {
            device.set_pad_mode(deck, mode);
        }
    }

    pub fn send_screens(&self, frames: Vec<Frame>) {
        if let Some(screens) = self.screen_device().and_then(|d| d.screens()) {
            screens.send(frames);
        }
    }

    /// Acts on the answer of a file dialog the controller pages opened.
    pub fn finish_dialog(&mut self) {
        crate::dialog::Then::finish(self, |c| &mut c.dialog);
    }

    pub fn show(
        &mut self,
        state: &EngineState,
        (quantize, snap): (bool, bool),
        turntable: [bool; DECKS],
        app: &AppFeedback,
    ) {
        self.list_new_natives();
        self.merge_default_mappings();
        let mut feedback = Feedback {
            jog_tension: app.jog_tension,
            tempo_fader_relative: app.tempo_fader_relative,
            s4: app.s4,
            browser: app.browser,
            knobs: app.knobs,
            focus: app.focus,
            ..feedback(state, quantize, turntable)
        };
        for ((((deck, stems), range), platter), warning) in feedback
            .decks
            .iter_mut()
            .zip(app.stems)
            .zip(app.tempo_ranges)
            .zip(app.platters)
            .zip(app.end_warnings)
        {
            deck.stems = stems;
            deck.tempo_range = range;
            deck.platter = platter;
            deck.end_warning = warning;
        }
        for (((deck, locked), live), refused) in feedback
            .decks
            .iter_mut()
            .zip(app.tempo_locked)
            .zip(app.live)
            .zip(app.load_refused)
        {
            deck.tempo_locked = locked;
            deck.live = live;
            deck.load_refused = refused;
        }
        for (deck, listed) in feedback.decks.iter_mut().zip(app.hotcue_colours) {
            for ((colour, set), listed) in
                deck.hotcue_colours.iter_mut().zip(deck.hotcues).zip(listed)
            {
                if let Some(listed) = listed.filter(|_| set != HotcueKind::Empty) {
                    *colour = listed;
                }
            }
        }
        feedback.snap = snap;
        feedback.audio_overloaded = app.audio_overloaded;
        feedback.fx_units = app.fx_units;
        feedback.deck_count = app.deck_count;
        feedback.stem_levels = app.stem_levels;
        feedback.stem_switch = app.stem_switch;
        feedback.audio_dropout = self
            .dropouts
            .update(app.audio_dropouts, std::time::Instant::now());
        for (unit, (steps, cells)) in feedback.fx.iter_mut().zip(app.pattern_steps) {
            unit.pattern_steps = steps;
            unit.pattern_cells = cells;
        }
        for ((deck, pad_fx), loop_size) in feedback
            .decks
            .iter_mut()
            .zip(app.pad_fx)
            .zip(app.loop_sizes)
        {
            deck.pad_fx = pad_fx;
            deck.loop_size = loop_size;
        }
        for (deck, sample_deck) in feedback.decks.iter_mut().zip(app.sample_deck) {
            deck.sample_deck = sample_deck;
        }
        for (c, (fx, on)) in feedback.channels.iter_mut().zip(app.mixer_fx) {
            c.mixer_fx = fx;
            c.mixer_fx_on = on;
        }
        for device in &mut self.devices {
            device.show(&feedback, &self.set);
        }
        self.send_leds(&feedback);
        for source in self.sources.values_mut() {
            source.follow(&feedback);
        }
        let stem_decks = self.stem_decks(&feedback);
        if stem_decks != self.stem_decks {
            self.stem_decks = stem_decks;
            self.direct.recheck();
        }
        self.shown = feedback;
        self.set_since.clear();
    }

    /// Puts a whole mapping set in place of this one and saves it (a restore
    /// from a backup, which keeps the old file first).
    pub(crate) fn replace_set(&mut self, set: MappingSet) {
        self.set = set;
        self.read_old_natives();
        self.hold_listed_natives();
        self.set_since.clear();
        self.save();
    }

    fn save(&mut self) {
        if self.path.as_os_str().is_empty() {
            return;
        }
        copies::keep(&self.path, fades_library::clock::LocalTime::now());
        if let Err(e) = self.set.save(&self.path) {
            self.message = Some(format!("Cannot save mappings: {e}"));
        }
    }

    fn connect(&mut self, name: &str, ctx: &egui::Context) {
        if !self.input_ports().iter().any(|p| p == name) {
            log::info!("MIDI input {name:?} not present yet");
            return;
        }
        let wake = ctx.clone();
        let clock = self.clock.as_ref().map(|handlers| handlers());
        match midi::Port::open(name, self.tx.clone(), move || wake.request_repaint(), clock) {
            Ok(port) => self.ports.push(port),
            Err(e) => self.message = Some(e),
        }
    }

    fn watch_ports(&mut self, ctx: &egui::Context) {
        if !self.system_midi || crate::memory::flags().no_midi_scan {
            return;
        }
        if let Some(ports) = self.port_scan.poll() {
            self.take_ports(ports, ctx);
        }
        ctx.request_repaint_after(PORT_CHECK);
        if self.port_scan.busy() || self.ports_checked.elapsed() < PORT_CHECK {
            return;
        }
        self.ports_checked = std::time::Instant::now();
        let wake = ctx.clone();
        self.port_scan.submit("listing the MIDI ports", move || {
            let ports = SystemPorts::list();
            wake.request_repaint();
            ports
        });
    }

    /// The MIDI ports listed afresh: opens the ones plugged in, lets go of
    /// the ones gone.
    fn take_ports(&mut self, ports: SystemPorts, ctx: &egui::Context) {
        self.system_ports = ports;
        let available = self.input_ports();
        let appeared: Vec<String> = available
            .iter()
            .filter(|p| !self.seen_inputs.contains(p))
            .cloned()
            .collect();
        self.seen_inputs.clone_from(&available);
        self.recognize(&appeared, ctx);
        let open: Vec<String> = self.ports.iter().map(|p| p.name.clone()).collect();
        let (add, gone) = port_changes(&self.set.midi_inputs, &open, &available);
        self.ports.retain(|p| !gone.contains(&p.name));
        for name in add {
            self.connect(&name, ctx);
        }
        self.watch_outputs();
    }

    pub fn events(&mut self, ctx: &egui::Context) -> Vec<(String, InputEvent, direct::Routed)> {
        self.watch_ports(ctx);
        let mut events = Vec::new();
        if !ctx.text_edit_focused() {
            let mut mapped = Vec::new();
            ctx.input(|i| {
                for e in &i.events {
                    if let egui::Event::Key {
                        key,
                        physical_key,
                        pressed,
                        repeat,
                        modifiers,
                    } = e
                    {
                        let name = keys::name(physical_key.unwrap_or(*key), *modifiers);
                        if *pressed && key_mapped(&self.set, &name) {
                            mapped.push((*key, *modifiers));
                        }
                        if *repeat {
                            // A held key repeats through the mapping's own
                            // repeat.
                            continue;
                        }
                        events.push((
                            KEYBOARD.to_owned(),
                            InputEvent {
                                input: Input::Key(name),
                                value: if *pressed { 1.0 } else { 0.0 },
                                raw: 0,
                                pressed: Some(*pressed),
                            },
                            direct::Routed::Ui(direct::Held::Nothing),
                        ));
                    }
                }
            });
            if !mapped.is_empty() {
                // Nor does it walk the keyboard focus (Tab, the arrows):
                // that would land on a text field, which then keeps every
                // key from the mappings.
                ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
            }
            ctx.input_mut(|i| {
                i.consume_key(egui::Modifiers::NONE, egui::Key::Space);
                // A key a mapping uses acts through the mapping only: the
                // list and the other panels do not also take it.
                for (key, modifiers) in mapped {
                    i.consume_key(modifiers, key);
                }
            });
        }
        events.extend(self.take_device_events());
        events
    }

    /// What the connected controllers sent since the last call, without
    /// the keyboard (the sleeping app looks for these to wake on).
    pub fn take_device_events(&mut self) -> Vec<(String, InputEvent, direct::Routed)> {
        let mut events = Vec::new();
        if let Some(raw) = &self.raw {
            while let Ok((source, event)) = raw.try_recv() {
                events.push((source, event, direct::Routed::Ui(direct::Held::Nothing)));
            }
        }
        while let Ok(event) = self.rx.try_recv() {
            events.push(event);
        }
        for (source, e, _) in &events {
            // Off by default: RUST_LOG=fades_app::controls=debug shows what
            // the controllers send, in the log file too.
            log::debug!("{source}: {} = {} (raw {})", e.input, e.value, e.raw);
        }
        events
    }

    /// An event as the router passes it on: sent straight to the engine
    /// when it has a route (tests; the app's router runs on its thread).
    #[cfg(test)]
    pub fn route(&self, source: &str, event: InputEvent) -> direct::Routed {
        let routed = self.direct.router.route(source, &event);
        self.routed
            .send((source.to_owned(), event, routed.clone()))
            .expect("the controls listen");
        routed
    }

    /// Whether the controls take every event as it comes, for learning:
    /// the direct path stays off meanwhile.
    pub fn direct_allowed(&self) -> bool {
        self.learn.is_none() && self.screen_learn.is_none()
    }

    /// What `event` from `source` maps to now, on a copy of its
    /// controller's state (the direct path's check).
    pub fn peek(&self, source: &str, event: &InputEvent) -> Vec<(Action, Trigger)> {
        if let Some(device) = self.devices.iter().find(|d| d.source() == source) {
            let listed = self
                .set
                .natives
                .as_ref()
                .is_some_and(|n| n.iter().any(|name| name == device.name()));
            return if listed {
                device.peek(&self.set, event)
            } else {
                Vec::new()
            };
        }
        let mut state = self
            .sources
            .get(source)
            .cloned()
            .unwrap_or_else(|| fades_control::relative::Source::for_port(source));
        self.set
            .map_source(event, &mut state, &self.shown, &|_| None)
    }

    pub fn map(&mut self, source: &str, event: &InputEvent) -> Vec<(Action, Trigger)> {
        if let Some(device) = self.devices.iter_mut().find(|d| d.source() == source) {
            // A native controller taken out of the list does nothing.
            let listed = self
                .set
                .natives
                .as_ref()
                .is_some_and(|n| n.iter().any(|name| name == device.name()));
            if !listed {
                return Vec::new();
            }
            let mut triggers = device.translate(&self.set, event);
            let name = device.name();
            triggers.extend(self.native_scripts(name, source, event));
            return triggers;
        }
        let state = self
            .sources
            .entry(source.to_owned())
            .or_insert_with(|| fades_control::relative::Source::for_port(source));
        let (shown, set_since) = (&self.shown, &self.set_since);
        let current = |action: Action| {
            if matches!(action, Action::Tempo { .. }) && shown.tempo_fader_relative {
                return None;
            }
            set_since
                .iter()
                .rev()
                .find(|(a, _)| *a == action)
                .map(|&(_, v)| v)
                .or_else(|| fades_control::output::position(action, shown))
        };
        let mut triggers = self.set.map_source(event, state, shown, &current);
        let calls = state
            .take_scripted()
            .into_iter()
            .map(|(at, e)| (at, fades_control::script::Cause::Input(e)))
            .collect::<Vec<_>>();
        for &(action, t) in &triggers {
            if let Trigger::Set(v) = t {
                self.set_since.push((action, v));
            }
        }
        if !calls.is_empty() {
            triggers.extend(self.run_scripts(source, false, calls));
        }
        triggers
    }

    pub fn repeats(&mut self, ctx: &egui::Context) -> Vec<(Action, Trigger)> {
        use fades_control::relative::REPEAT_PERIOD;
        let now = std::time::Instant::now();
        let behind = now.saturating_duration_since(self.repeat_at);
        if behind >= REPEAT_PERIOD {
            let periods = behind.as_nanos() / REPEAT_PERIOD.as_nanos();
            self.repeat_at += REPEAT_PERIOD * u32::try_from(periods).unwrap_or(u32::MAX);
        }
        let mut out = Vec::new();
        for device in &mut self.devices {
            out.extend(device.tick());
            if device.busy() {
                ctx.request_repaint_after(std::time::Duration::from_millis(20));
            }
            if let Some(step) = device.animation() {
                ctx.request_repaint_after(step);
            }
        }
        out.extend(self.script_timers(ctx));
        while self.repeat_at <= now {
            self.repeat_at += REPEAT_PERIOD;
            for source in self.sources.values_mut() {
                out.extend(self.set.repeat_tick(source, &self.shown));
            }
        }
        if self
            .sources
            .values()
            .any(fades_control::relative::Source::repeating)
        {
            ctx.request_repaint_after(self.repeat_at - now);
        }
        out
    }

    /// Whether a controller is plugged in: a native one, or a MIDI one
    /// with its port open (the keyboard does not count).
    pub fn controller_connected(&self) -> bool {
        !self.ports.is_empty() || self.devices.iter().any(|d| d.connected())
    }

    pub fn native_connected(&self, name: &str) -> bool {
        self.devices
            .iter()
            .any(|d| d.name() == name && d.connected())
    }

    pub fn device_section(&mut self, ui: &mut Ui, name: &str) {
        let Some(device) = self.devices.iter().find(|d| d.name() == name) else {
            text::note(ui, tr("Not available on this system."));
            return;
        };
        if device.connected() {
            ui.label(tr("Connected."));
        } else {
            text::note(ui, tr("Not found (plug it in any time)."));
        }
        for line in device.status() {
            text::note(ui, line);
        }
        screen_driver_setup(ui, device.as_ref());
        text::note(ui, tr("Device Target: each side's deck."));
    }

    fn import_tsi(&mut self, _ctx: &egui::Context) {
        let documents = crate::dirs::home().join(fades_formats::interop::DATA_DIR);
        self.dialog.open(
            move || {
                crate::native_dialog::FileDialog::new()
                    .add_filter("Settings / mappings", &["tsi"])
                    .set_directory(&documents)
                    .pick_file()
            },
            |c: &mut Self, path| c.import_tsi_from(&path),
        );
    }

    fn import_tsi_from(&mut self, path: &std::path::Path) {
        let tsi = match fades_formats::tsi::Tsi::from_path(path) {
            Ok(tsi) => tsi,
            Err(e) => {
                self.message = Some(format!("Cannot read {}: {e}", path.display()));
                return;
            }
        };
        let mut imported = 0;
        let mut leds = 0;
        let mut skipped = 0;
        let mut tables = Vec::new();
        let mut imported_ports = Vec::new();
        let mut results: Vec<_> = tsi
            .devices
            .iter()
            .map(fades_control::tsi_import::import)
            .collect();
        let modifiers_apart = fades_control::tsi_import::separate_modifiers(&mut results);
        for (device, result) in tsi.devices.iter().zip(results) {
            let Some(d) = result.device else {
                tables.push(fades_control::table::from_tsi(device));
                continue;
            };
            imported += result.mappings.len();
            skipped += result.skipped;
            for m in result.mappings {
                self.set.upsert(m);
            }
            for r in result.pair_ranges {
                self.set.set_pair_range(r);
            }
            leds += result.outputs.len();
            let out_port = fades_control::tsi_import::port_name(&device.out_port);
            self.import_outputs(result.outputs, out_port);
            imported_ports.push(d.in_port.clone());
            self.set.add_device(d);
            self.manager.selected = Some(manager::Selected::Device(self.set.devices.len() - 1));
            self.manager.row = None;
            let in_port = fades_control::tsi_import::port_name(&device.in_port).to_owned();
            if !in_port.is_empty()
                && in_port != "None"
                && !self.set.midi_inputs.contains(&in_port)
                && self.system_ports.inputs.contains(&in_port)
            {
                self.set.midi_inputs.push(in_port);
            }
        }
        self.sync_tables();
        // Imported rows are the user's own, even under a stock model's name.
        let owners: Vec<_> = self
            .set
            .devices
            .iter()
            .filter(|d| imported_ports.contains(&d.in_port))
            .map(|d| fades_control::table::Owner::Device(d.id))
            .collect();
        for owner in &owners {
            self.set.fork_table(owner);
        }
        for file in tables {
            let owner = match &file.target {
                fades_control::table::For::Native(name) => {
                    fades_control::table::Owner::Native(name.clone())
                }
                _ => match self
                    .set
                    .devices
                    .iter()
                    .find(|d| d.kind == fades_control::device::Kind::Keyboard)
                {
                    Some(k) => fades_control::table::Owner::Device(k.id),
                    None => continue,
                },
            };
            imported += file.mappings.len();
            skipped += file.skipped;
            self.add_imported(&owner, vec![file]);
        }
        let mut message = format!(
            "Imported {imported} mappings and {leds} LED outputs ({skipped} unsupported skipped)"
        );
        if !modifiers_apart {
            message.push_str(". Devices on one port share some modifiers (more than eight in all)");
        }
        self.message = Some(message);
        self.save();
    }
}

#[derive(Clone, Copy)]
pub struct AppFeedback {
    pub jog_tension: u8,
    pub mixer_fx: [(u8, bool); 4],
    pub browser: BrowserFeedback,
    pub knobs: MixerKnobs,
    pub focus: usize,
    pub platters: [fades_control::feedback::PlatterFeedback; DECKS],
    pub tempo_ranges: [u8; DECKS],
    pub loop_sizes: [u8; DECKS],
    pub audio_overloaded: bool,
    pub fx_units: u8,
    /// Decks shown in the app (2 or 4).
    pub deck_count: u8,
    /// Each deck's stem levels, in slot order.
    pub stem_levels: [[f32; STEMS]; DECKS],
    /// The channels whose strip is switched to STEM.
    pub stem_switch: [bool; DECKS],
    /// The engine's dropout count so far.
    pub audio_dropouts: u64,
    pub pattern_steps: [(u16, u8); fades_control::feedback::FX_UNITS],
    pub stems: [Option<[StemFeedback; STEMS]>; DECKS],
    pub sample_deck: [Option<fades_control::feedback::SampleFeedback>; DECKS],
    pub end_warnings: [bool; DECKS],
    pub tempo_locked: [bool; DECKS],
    pub live: [bool; DECKS],
    pub pad_fx: [[u16; 2]; DECKS],
    pub tempo_fader_relative: bool,
    pub s4: fades_control::s4_options::S4Options,
    /// Per deck, whether the app refuses a load onto it now.
    pub load_refused: [bool; DECKS],
    /// Per deck, each hotcue pad's colour from the deck's cue list
    /// (`cue_look::colour`: a section start lights in its part's colour);
    /// `None` where the list has none, which keeps the type's colour.
    pub hotcue_colours: [[Option<[u8; 3]>; fades_engine::HOTCUES]; DECKS],
}

const PORT_CHECK: std::time::Duration = std::time::Duration::from_secs(2);

/// Whether a keyboard mapping uses the key named `name`.
fn key_mapped(set: &MappingSet, name: &str) -> bool {
    set.mappings
        .iter()
        .any(|m| matches!(&m.input, Input::Key(key) if key == name))
}

/// The MIDI ports of the system.
#[derive(Debug, Default)]
struct SystemPorts {
    inputs: Vec<String>,
    outputs: Vec<String>,
}

impl SystemPorts {
    /// Asks the system: can take seconds while a device is waking up.
    fn list() -> Self {
        Self {
            inputs: crate::device_scan::timed("the MIDI inputs", midi::input_ports),
            outputs: crate::device_scan::timed("the MIDI outputs", midi::output_ports),
        }
    }
}

fn port_changes(
    wanted: &[String],
    open: &[String],
    available: &[String],
) -> (Vec<String>, Vec<String>) {
    let add = wanted
        .iter()
        .filter(|n| available.contains(n) && !open.contains(n))
        .cloned()
        .collect();
    let gone = open
        .iter()
        .filter(|n| !available.contains(n))
        .cloned()
        .collect();
    (add, gone)
}

/// The pads of a deck in the mode its controller is in.
#[derive(Debug, Clone, PartialEq)]
pub struct PadPanel {
    pub names: Vec<String>,
    /// The mode shown.
    pub mode: usize,
    /// The mode the controller is in.
    pub controller_mode: usize,
    pub pads: [Option<Action>; fades_control::pad_modes::PADS],
    pub lit: [bool; fades_control::pad_modes::PADS],
}

fn lit(value: fades_control::output::OutValue) -> bool {
    use fades_control::output::OutValue;
    match value {
        OutValue::OnOff(on) | OutValue::Pulse(on) => on,
        OutValue::Number { value, min, .. } => value > min,
    }
}

pub(crate) const KEYBOARD: &str = "keyboard";

/// Whether the audio device `output` is the sound card of the controller
/// named `controller`, whose name the card's name contains.
fn plays_through(output: &str, controller: &str) -> bool {
    !controller.is_empty() && output.contains(controller)
}

fn hotcue_kind(kind: CueKind) -> HotcueKind {
    match kind {
        CueKind::FadeIn => HotcueKind::FadeIn,
        CueKind::FadeOut => HotcueKind::FadeOut,
        CueKind::Load => HotcueKind::Load,
        CueKind::Grid => HotcueKind::Grid,
        CueKind::Loop => HotcueKind::Loop,
        // Drop and break are our own types: plain cues to the controllers.
        CueKind::Cue | CueKind::Drop | CueKind::Break | CueKind::Section | CueKind::Other(_) => {
            HotcueKind::Cue
        }
    }
}

#[allow(clippy::cast_possible_truncation)]
fn feedback(state: &EngineState, quantize: bool, turntable: [bool; DECKS]) -> Feedback {
    let r = &state.loop_recorder;
    let mut f = Feedback {
        quantize,
        clock_master: fades_control::feedback::clock_leads(state.sync.master, state.sync.auto),
        loop_recorder: fades_control::feedback::LoopRecorderFeedback {
            state: r.state.code(),
            undo: r.undo,
            size: u8::try_from(r.size).unwrap_or(0),
            source: u8::try_from(r.source.index()).unwrap_or(0),
            dry_wet: r.dry_wet,
            position: r.position,
        },
        ..Feedback::default()
    };
    for (deck, d) in f.decks.iter_mut().enumerate().take(DECKS) {
        let s = &state.decks[deck];
        d.loaded = s.loaded;
        d.playing = s.playing;
        d.tempo = s.tempo;
        d.synced = state.sync.synced[deck];
        d.master = state.sync.master == Some(deck);
        d.reverse = s.reverse;
        d.keylock = s.keylock;
        d.loop_active = s.loop_active;
        d.in_loop = s.loop_active
            && s.loop_start_s
                .zip(s.loop_end_s)
                .is_some_and(|(a, b)| (a..b).contains(&s.position_s));
        d.turntable = turntable[deck];
        d.position_s = s.position_s;
        d.duration_s = s.duration_s;
        d.hotcues = s
            .hotcues
            .map(|h| h.map_or(HotcueKind::Empty, |h| hotcue_kind(h.kind)));
        d.hotcue_colours = s
            .hotcues
            .map(|h| h.map_or([0; 3], |h| crate::theme::cue_type_rgb(h.kind)));
        d.freeze_held = s.freeze.map_or(0, |f| f.held);
    }
    for (ch, c) in f.channels.iter_mut().enumerate().take(DECKS) {
        c.cue = state.mixer.channels[ch].cue;
        c.fx_assign = state.fx.assign[ch];
        c.xfader_side = match state.mixer.channels[ch].assign {
            fades_engine::Assign::Thru => None,
            fades_engine::Assign::A => Some(false),
            fades_engine::Assign::B => Some(true),
        };
        c.level = state.mixer.channel_peaks[ch];
        c.mute = state.mixer.channels[ch].mute;
    }
    f.master_level = state.mixer.master_peak;
    f.ticks = state.ticks;
    f.master_tick = state.master_tick;
    for (unit, fx) in f.fx.iter_mut().zip(&state.fx.units) {
        unit.on = fx.on;
        unit.mode = match fx.mode {
            FxMode::Group => 0,
            FxMode::Single => 1,
            FxMode::DrumMachine => 2,
        };
        unit.pattern_step = fx.pattern.step.map(|s| s as u8);
        unit.buttons = std::array::from_fn(|i| match fx.mode {
            FxMode::Group => fx.slots[i].on,
            FxMode::Single => fx.buttons[i],
            FxMode::DrumMachine => i == 2 && fx.pattern.duck,
        });
    }
    f
}

/// The button that sets up a controller's screen interface when Windows
/// gives it to another driver, and how the last setup went.
fn screen_driver_setup(ui: &mut Ui, device: &dyn Controller) {
    use fades_control::screen_driver::{self, Failure, Setup};
    let Some(interface) = device
        .screens()
        .and_then(fades_control::controller::ScreenSink::missing_driver)
    else {
        return;
    };
    let state = screen_driver::state();
    let note = match state {
        Setup::Idle => None,
        Setup::Running => Some(tr("Setting up the screens: accept the Windows prompt.")),
        Setup::Done => Some(tr("Screens set up; they light up in a few seconds.")),
        Setup::Failed(Failure::Declined) => Some(tr(
            "The screens were not set up: the administrator prompt was declined.",
        )),
        Setup::Failed(Failure::Absent) => Some(tr(
            "The screens were not set up: the controller is not plugged in.",
        )),
        Setup::Failed(Failure::Driver) => Some(tr(
            "Windows did not install the WinUSB driver for the screens.",
        )),
        Setup::Failed(Failure::Register) => {
            Some(tr("Windows did not register the screens' interface."))
        }
        Setup::Failed(Failure::Other) => Some(tr("The screens could not be set up.")),
    };
    if let Some(note) = note {
        text::note(ui, note);
    }
    let running = state == Setup::Running;
    if ui
        .add_enabled(!running, egui::Button::new(tr("Enable screens")))
        .on_hover_text(tr(
            "Puts the WinUSB driver that comes with Windows on the screens' USB interface; Windows asks for administrator rights",
        ))
        .clicked()
    {
        screen_driver::start(interface);
    }
    if running {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(500));
    }
}

#[cfg(test)]
mod native_tests;

#[cfg(test)]
mod tests {

    #[test]
    fn only_a_key_a_mapping_uses_counts_as_mapped() {
        let mut set = MappingSet::default();
        set.mappings.push(fades_control::Mapping::new(
            Input::Key("Down".into()),
            Action::BrowserUpDown,
            fades_control::Interaction::Relative,
        ));
        assert!(key_mapped(&set, "Down"));
        assert!(!key_mapped(&set, "Up"));
    }

    #[test]
    fn the_ports_are_those_last_listed_and_the_system_is_not_asked_meanwhile() {
        let ctx = egui::Context::default();
        let mut c = Controls::detached();
        assert!(c.input_ports().is_empty() && c.output_ports().is_empty());
        let listed = |inputs: &[&str]| SystemPorts {
            inputs: inputs.iter().map(|&p| p.to_owned()).collect(),
            outputs: vec!["Out".to_owned()],
        };
        c.take_ports(listed(&["No such input"]), &ctx);
        assert_eq!(c.input_ports(), ["No such input"]);
        assert_eq!(c.output_ports(), ["Out"]);
        assert_eq!(c.seen_inputs, ["No such input"]);
        c.take_ports(listed(&[]), &ctx);
        assert!(c.input_ports().is_empty() && c.seen_inputs.is_empty());
    }

    #[test]
    fn the_shipped_mappings_start_on_the_built_in_keys() {
        let shipped = include_str!("../assets/default-mappings.json");
        let (set, _) = MappingSet::from_json(shipped).unwrap();
        let keys = |set: &MappingSet| {
            let is_key = |m: &&fades_control::Mapping| matches!(m.input, Input::Key(_));
            set.mappings.iter().filter(is_key).count()
        };
        assert_eq!(keys(&set), 0, "the keys are the app's, not the file's");
        let mut c = Controls::detached_with(set);
        c.refresh_stock_tables();
        assert_eq!(keys(&c.set), MappingSet::default_keyboard().len());
    }
    use super::*;

    use fades_engine::HotcuePoint;

    /// A native driver without a device: plugged in or not, as told.
    struct Native {
        layout: &'static fades_control::s4mk3::Layout,
        connected: bool,
    }

    impl Controller for Native {
        fn name(&self) -> &'static str {
            self.layout.name
        }
        fn source(&self) -> &'static str {
            self.layout.source
        }
        fn connected(&self) -> bool {
            self.connected
        }
        fn default_mappings(&self) -> Vec<fades_control::Mapping> {
            (self.layout.default_mappings)()
        }
        fn upgrade_mapping(&self, m: &fades_control::Mapping) -> Option<fades_control::Mapping> {
            self.layout.upgrade.and_then(|upgrade| upgrade(m))
        }
        fn owns_input(&self, input: &Input) -> bool {
            matches!(input, Input::Hid(name) if self.layout.has(name))
        }
        fn pad_mode(&self, _deck: usize) -> Option<fades_control::pad_modes::PadMode> {
            Some(fades_control::pad_modes::PadMode::HotcuesStems)
        }
    }

    #[test]
    fn only_a_plugged_controller_tells_a_deck_its_pad_mode() {
        let mut c = Controls::detached();
        let layout =
            fades_control::kontrol::layout(fades_control::kontrol::s4mk2::NAME).expect("layout");
        c.devices.push(Box::new(Native {
            layout,
            connected: false,
        }));
        assert_eq!(c.pad_mode(0), None, "a driver waiting for its controller");
        c.devices.push(Box::new(Native {
            layout,
            connected: true,
        }));
        assert_eq!(
            c.pad_mode(0),
            Some(fades_control::pad_modes::PadMode::HotcuesStems),
            "plugged in"
        );
    }

    #[test]
    fn the_stock_rows_of_the_controller_plugged_in_are_in_use_after_a_start() {
        let mk2 = fades_control::kontrol::s4mk2::NAME;
        let mk3 = fades_control::s4mk3::NAME;
        let table = |id, name: &str| {
            format!(
                r#"{{"id":{id},"owner":{{"Native":"{name}"}},"name":"{name}","stock":"{name}","untouched":true,"active":true}}"#
            )
        };
        let saved = format!(
            r#"{{"mappings":[{{"input":{{"Hid":"Mixer.A.Gain"}},"action":{{"action":"Gain","channel":0}},"interaction":"Direct"}}],"midi_inputs":[],"tables":[{},{}],"natives":["{mk2}"]}}"#,
            table(1, mk2),
            table(2, mk3)
        );
        let (set, skipped) = MappingSet::from_json(&saved).expect("readable");
        assert_eq!(skipped, 0);
        let mut c = Controls::detached_with(set);
        for (name, connected) in [(mk3, false), (mk2, true)] {
            let layout = fades_control::kontrol::layout(name).expect("layout");
            c.devices.push(Box::new(Native { layout, connected }));
            c.merged.push(false);
        }
        c.refresh_stock_tables();
        c.merge_default_mappings();
        let mk2_layout = fades_control::kontrol::layout(mk2).expect("layout");
        let live: Vec<fades_control::Mapping> = c
            .set
            .mappings
            .iter()
            .filter(|m| matches!(&m.input, Input::Hid(name) if mk2_layout.has(name)))
            .cloned()
            .collect();
        let stock: Vec<_> = (mk2_layout.default_mappings)()
            .into_iter()
            .map(|m| fades_control::Mapping {
                native: Some(mk2.to_owned()),
                ..m
            })
            .collect();
        assert_eq!(live, stock, "the controller's own rows");
        let gain: Vec<_> = live
            .iter()
            .filter(|m| m.input == Input::Hid("Mixer.A.Gain".into()))
            .map(|m| (m.action, m.interaction, m.encoder))
            .collect();
        assert_eq!(
            gain,
            [(
                Action::Gain { channel: 0 },
                fades_control::Interaction::Relative,
                fades_control::relative::Encoder::TwosComplement
            )]
        );
    }

    #[test]
    fn a_controller_card_is_recognised_by_its_name() {
        assert!(plays_through("Traktor Kontrol S4 MK3", "Kontrol S4 MK3"));
        assert!(plays_through(
            "Speakers (Traktor Kontrol S3)",
            fades_control::kontrol::s3::NAME
        ));
        assert!(!plays_through("MacBook Pro Speakers", "Kontrol S4 MK3"));
        assert!(!plays_through("offline", ""));
    }

    #[test]
    fn ports_plugged_in_open_and_unplugged_ones_close() {
        let s = |v: &[&str]| v.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        let (add, gone) = port_changes(&s(&["X1", "MPK"]), &s(&["MPK"]), &s(&["X1", "MPK"]));
        assert_eq!((add, gone), (s(&["X1"]), s(&[])));
        let (add, gone) = port_changes(&s(&["X1", "MPK"]), &s(&["X1", "MPK"]), &s(&["X1"]));
        assert_eq!((add, gone), (s(&[]), s(&["MPK"])));
        let (add, _) = port_changes(&s(&[]), &s(&[]), &s(&["X1"]));
        assert_eq!(add, Vec::<String>::new());
    }

    #[test]
    fn feedback_reflects_decks_mixer_and_fx() {
        let mut state = EngineState::default();
        state.decks[1].loaded = true;
        state.decks[1].playing = true;
        let hotcue = |kind| {
            Some(HotcuePoint {
                start_s: 1.0,
                kind,
                loop_s: None,
            })
        };
        state.decks[1].hotcues[0] = hotcue(CueKind::Cue);
        state.decks[1].hotcues[2] = hotcue(CueKind::Loop);
        state.decks[1].hotcues[3] = hotcue(CueKind::FadeOut);
        state.sync.master = Some(1);
        state.mixer.channels[3].cue = true;
        state.fx.assign[0][1] = true;
        state.mixer.channels[1].assign = fades_engine::Assign::B;
        state.fx.units[2].on = true;
        state.fx.units[2].mode = FxMode::Single;
        state.fx.units[2].buttons = [false, true, false];
        let f = feedback(&state, true, [false, true, false, false]);
        let d = &f.decks[1];
        assert!(d.loaded && d.playing && d.master && d.turntable);
        assert_eq!(
            d.hotcues[..4],
            [
                HotcueKind::Cue,
                HotcueKind::Empty,
                HotcueKind::Loop,
                HotcueKind::FadeOut
            ]
        );
        assert_eq!(
            d.hotcue_colours[..4],
            [
                crate::theme::cue_type_rgb(CueKind::Cue),
                [0; 3],
                crate::theme::cue_type_rgb(CueKind::Loop),
                crate::theme::cue_type_rgb(CueKind::FadeOut)
            ],
            "the controllers light each hotcue in its type's colour"
        );
        assert!(f.channels[3].cue && f.channels[0].fx_assign[1]);
        assert_eq!(f.channels[1].xfader_side, Some(true));
        assert_eq!(f.channels[2].xfader_side, None, "thru");
        assert!(f.fx[2].on && f.fx[2].buttons == [false, true, false]);
        assert!(f.quantize && !f.decks[0].loaded);
        assert!(!f.clock_master, "deck B leads, not the clock");
        state.decks[0].keylock = true;
        state.mixer.channels[2].mute = true;
        state.ticks[3] = true;
        state.decks[0].loop_active = true;
        state.decks[0].loop_start_s = Some(1.0);
        state.decks[0].loop_end_s = Some(2.0);
        state.decks[0].position_s = 1.5;
        let f = feedback(&state, true, [false; DECKS]);
        assert!(f.decks[0].keylock && f.channels[2].mute && f.ticks[3]);
        assert!(f.decks[0].in_loop && f.fx[2].mode == 1);
        state.fx.units[1].mode = FxMode::DrumMachine;
        state.fx.units[1].pattern.duck = true;
        let f = feedback(&state, true, [false; DECKS]);
        assert_eq!(f.fx[1].buttons, [false, false, true]);
        state.sync.master = None;
        assert!(feedback(&state, true, [false; DECKS]).clock_master);
        state.sync.auto = true;
        assert!(
            !feedback(&state, true, [false; DECKS]).clock_master,
            "auto master waits for a deck"
        );
    }
}
