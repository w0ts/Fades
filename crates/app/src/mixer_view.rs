use eframe::egui::{self, RichText, Ui};
use fades_control::{Action, StemPart, Trigger};
use fades_engine::{
    Assign, Band, ChannelState, Command, Dynamics, EngineState, FilterSetting, FxCommand,
    MAX_KEY_ADJUST, MIXER_FX_SLOTS, MixerCommand, MixerFx, MixerState, eq_gain, fader_gain,
    filter_setting,
};

use crate::i18n::tr;
use crate::mixer_layout::{
    self, COLUMN_SPACING, CUE_BUTTON, CUE_SPACE, Channel, FADER_GAP, Facts, INPUT_BUTTON,
    LIVE_LABEL, Layout, Levels, MiniColumn, ROUTING_ROW, ROW_SPACING, RowMixer, STEM_SWITCH,
    STRIP_GAP, STRIP_SPACING, caption, column_width, diameter, knob_row,
};
use crate::theme;
use crate::toolkit::knob;
use crate::toolkit::{Button, Fader, Knob, Level, palette, value};
use crate::widgets::{self, meter};

/// The decks shown as their mixer strip only, and how to show one's menu;
/// and the mixer's own layout panel, on its card's background.
pub struct StripMenu<'a> {
    pub folded: [bool; 4],
    pub show: &'a mut dyn FnMut(usize, &mut Ui),
    pub layout: &'a mut dyn FnMut(&mut Ui),
}

/// Where a row's mixer was drawn: its card and its row of strips.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drawn {
    pub card: egui::Rect,
    pub strips: egui::Rect,
}

pub fn gain_db(knob: f32) -> f32 {
    let linear = 4.0 * knob.clamp(0.0, 1.0).powi(2);
    if linear > 0.0 {
        20.0 * linear.log10()
    } else {
        f32::NEG_INFINITY
    }
}

pub fn gain_knob(db: f32) -> f32 {
    (10f32.powf(db / 20.0) / 4.0).sqrt().clamp(0.0, 1.0)
}

/// The EQ knob for a gain in dB: the inverse of the EQ law.
pub fn eq_knob(db: f32) -> f32 {
    let knob = if db <= 0.0 {
        0.5 * 10f32.powf(db / 40.0)
    } else {
        0.5 + 0.5 * db / 6.0
    };
    knob.clamp(0.0, 1.0)
}

/// One decibel up or down, onto whole decibels; up from silence starts
/// at -30 dB.
fn next_db(db: f32, up: bool) -> f32 {
    if !db.is_finite() {
        return if up { -30.0 } else { db };
    }
    if up {
        (db + 1e-3).floor() + 1.0
    } else {
        (db - 1e-3).ceil() - 1.0
    }
}

/// One whole unit up or down, for a value counted in `units` per 1.0.
fn next_unit(value: f32, units: f32, up: bool) -> f32 {
    let at = value * units;
    let next = if up {
        (at + 1e-3).floor() + 1.0
    } else {
        (at - 1e-3).ceil() - 1.0
    };
    next / units
}

fn gain_step(knob: f32, up: bool) -> f32 {
    gain_knob(next_db(gain_db(knob), up))
}

fn eq_step(knob: f32, up: bool) -> f32 {
    eq_knob(next_db(20.0 * eq_gain(knob).log10(), up))
}

/// One semitone on the key knob (-1..1 for the whole key range).
fn key_step(knob: f32, up: bool) -> f32 {
    next_unit(knob, MAX_KEY_ADJUST, up)
}

/// How a mixer knob reads and steps.
#[derive(Clone, Copy)]
struct Units {
    readout: Option<fn(f32) -> String>,
    /// None: one percent.
    step: Option<fn(f32, bool) -> f32>,
}

#[derive(Debug, Clone, Copy)]
struct ChannelControls {
    gain: f32,
    eq: [f32; 4],
    filter: f32,
    fader: f32,
    cue: bool,
    assign: Assign,
    kill: [bool; 4],
    filter_on: bool,
    fx: u8,
    balance: f32,
    mute: bool,
}

impl Default for ChannelControls {
    fn default() -> Self {
        let ChannelState {
            gain_db,
            eq,
            filter,
            fader,
            cue,
            assign,
            auto_gain_db: _,
            balance,
            mute,
        } = ChannelState::default();
        Self {
            gain: gain_knob(gain_db),
            eq,
            filter,
            fader,
            cue,
            assign,
            kill: [false; 4],
            filter_on: true,
            fx: 0,
            balance,
            mute,
        }
    }
}

impl ChannelControls {
    fn eq_sent(&self, band: usize) -> f32 {
        if self.kill[band] { 0.0 } else { self.eq[band] }
    }

    fn filter_sent(&self) -> f32 {
        if self.filter_on { self.filter } else { 0.0 }
    }

    /// The filter / FX knob turned to `value`, on screen or from a
    /// controller: it switches on away from the middle, off back in it.
    fn turn_filter(&mut self, value: f32) {
        self.filter = value;
        self.filter_on = on_after_turn(value);
    }
}

/// A press flips an on/off state; a latched switch on the controller sets it.
fn latch(current: bool, trigger: Trigger) -> Option<bool> {
    match trigger {
        Trigger::Press => Some(!current),
        Trigger::Set(v) => Some(v > 0.5),
        Trigger::Release | Trigger::Delta(_) | Trigger::Reset => None,
    }
}

pub(crate) fn level(current: f32, trigger: Trigger) -> Option<f32> {
    match trigger {
        Trigger::Set(v) => Some(v.clamp(0.0, 1.0)),
        Trigger::Delta(d) => Some((current + d * STEP).clamp(0.0, 1.0)),
        Trigger::Press | Trigger::Release | Trigger::Reset => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MixerStatus {
    pub gain: [f32; 4],
    pub eq: [[f32; 4]; 4],
    pub balance: [f32; 4],
    pub cue: [bool; 4],
    pub assign: [u8; 4],
    pub master_volume: f32,
    pub cue_mix: f32,
    pub cue_volume: f32,
    pub fader: [f32; 4],
    pub filter: [f32; 4],
    pub filter_on: [bool; 4],
    pub fx: [u8; 4],
    pub kill: [[bool; 4]; 4],
    pub mute: [bool; 4],
    pub crossfader: f32,
    pub master_balance: f32,
    pub limiter: bool,
    /// The gentle compressor ahead of the limiter (read as off from older
    /// settings).
    pub compressor: bool,
    pub color_parameter: f32,
    /// How hard the master compressor works, 0 to 1.
    pub compressor_amount: f32,
}

impl Default for MixerStatus {
    fn default() -> Self {
        MixerView::new().status()
    }
}

fn side_assign(current: Assign, side: Assign, on: bool) -> Assign {
    if on {
        side
    } else if current == side {
        Assign::Thru
    } else {
        current
    }
}

fn assign_code(assign: Assign) -> u8 {
    match assign {
        Assign::Thru => 0,
        Assign::A => 1,
        Assign::B => 2,
    }
}

fn assign_of(code: u8) -> Assign {
    match code {
        1 => Assign::A,
        2 => Assign::B,
        _ => Assign::Thru,
    }
}

const BANDS: [Band; 4] = [Band::Low, Band::Mid, Band::High, Band::MidLow];

/// A controller MAIN knob that sets the level in hardware.
#[derive(Debug, Clone, Copy, PartialEq)]
struct HardwareMain {
    /// The audio plays through that controller: the software master stays at
    /// full and the MAIN on screen shows the knob.
    on: bool,
    level: f32,
}

impl Default for HardwareMain {
    fn default() -> Self {
        Self {
            on: false,
            level: 1.0,
        }
    }
}

pub struct MixerView {
    channels: [ChannelControls; 4],
    crossfader: f32,
    curve: f32,
    master: f32,
    hardware_main: HardwareMain,
    master_balance: f32,
    cue_mix: f32,
    cue_volume: f32,
    dynamics: Dynamics,
    compressor_amount: f32,
    pub fx_units: usize,
    pub four_band: bool,
    /// Where this frame drew each mini strip's columns: channel, column,
    /// left edge (tests).
    pub(crate) drawn_columns: Vec<(usize, MiniColumn, f32)>,
    /// Where this frame drew each channel's FX routing row: its top
    /// (tests).
    pub(crate) drawn_routing: [Option<f32>; 4],
    /// Which channels play a live input, and the input pair feeding each.
    pub live: [bool; 4],
    pub routing: [Option<(u16, u16)>; 4],
    /// How many inputs the audio device has.
    pub inputs: u16,
    /// An input pair picked in a live strip, for the app to apply.
    pub picked_input: Option<(usize, Option<(u16, u16)>)>,
    /// Each deck's stems, while its track has them.
    pub stems: [Option<[crate::screen::StemOverlay; 4]>; 4],
    /// Where each channel sets its stem volumes.
    stem_levels: [StemLevels; 4],
    mixer_fx_slots: [MixerFx; 4],
    /// The fade-out last sent to the engine (`None` before the first).
    mixer_fx_fade: Option<f32>,
    held_select: Option<(u8, bool)>,
    held_on: [Option<bool>; 4],
    fx_dirty: [bool; 4],
    color_parameter: f32,
    parameter_dirty: bool,
    pub meter_gain: f32,
    lock: MixerLock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)]
pub struct MixerLock {
    pub channel: bool,
    pub eq_gain: bool,
    pub master: bool,
    pub fx: bool,
}

impl MixerLock {
    pub fn locks(self, action: Action) -> bool {
        match action {
            Action::Volume { .. } | Action::Balance { .. } | Action::Crossfader => self.channel,
            Action::Gain { .. } | Action::Eq { .. } | Action::EqKill { .. } => self.eq_gain,
            Action::MasterVolume => self.master,
            Action::Filter { .. }
            | Action::MixerFxOn { .. }
            | Action::MixerFxSelect { .. }
            | Action::ChannelFxSelect { .. }
            | Action::MixerFxNext => self.fx,
            _ => false,
        }
    }
}

pub fn channel_meter_gain(headroom_db: f32, apply: bool) -> f32 {
    const MINUS_3_DB: f32 = 0.707_95;
    if apply {
        MINUS_3_DB * 10f32.powf(headroom_db * 0.05)
    } else {
        MINUS_3_DB
    }
}

impl MixerView {
    pub fn new() -> Self {
        let defaults = MixerState::default();
        let mut channels = [ChannelControls::default(); 4];
        channels[0].assign = Assign::A;
        channels[1].assign = Assign::B;
        channels[2].assign = Assign::A;
        channels[3].assign = Assign::B;
        Self {
            channels,
            crossfader: defaults.crossfader,
            curve: defaults.crossfader_curve,
            master: defaults.master_volume,
            hardware_main: HardwareMain::default(),
            master_balance: defaults.master_balance,
            cue_mix: defaults.cue_mix,
            cue_volume: defaults.cue_volume,
            dynamics: defaults.dynamics,
            compressor_amount: fades_engine::BUS_DEFAULT_AMOUNT,
            fx_units: 2,
            four_band: false,
            drawn_columns: Vec::new(),
            drawn_routing: [None; 4],
            live: [false; 4],
            routing: [None; 4],
            inputs: 0,
            picked_input: None,
            stems: Default::default(),
            stem_levels: [StemLevels::Deck; 4],
            mixer_fx_slots: MIXER_FX_SLOTS,
            mixer_fx_fade: None,
            held_select: None,
            held_on: [None; 4],
            fx_dirty: [false; 4],
            color_parameter: 0.5,
            parameter_dirty: false,
            meter_gain: channel_meter_gain(fades_engine::DEFAULT_HEADROOM_DB, false),
            lock: MixerLock::default(),
        }
    }

    pub fn set_lock(&mut self, lock: MixerLock, out: &mut Vec<Command>) {
        if lock.channel && !self.lock.channel {
            let defaults = ChannelControls::default();
            for c in &mut self.channels {
                c.fader = defaults.fader;
                c.eq = defaults.eq;
                c.kill = defaults.kill;
                c.gain = defaults.gain;
                c.balance = defaults.balance;
            }
            self.crossfader = MixerState::default().crossfader;
            out.extend(self.all_commands());
        }
        self.lock = lock;
    }

    fn fx_commands(&self, i: usize, out: &mut Vec<Command>) {
        let c = &self.channels[i];
        let effect = (c.fx > 0).then(|| self.mixer_fx_slots[usize::from(c.fx - 1).min(3)]);
        let filter = if effect.is_some() {
            0.0
        } else {
            c.filter_sent()
        };
        out.push(Command::Mixer(MixerCommand::Filter(i, filter)));
        out.push(Command::Fx(FxCommand::MixerFxSelect(i, effect)));
        out.push(Command::Fx(FxCommand::MixerFxOn(i, c.filter_on)));
        out.push(Command::Fx(FxCommand::MixerFxKnob(i, c.filter)));
    }

    /// Seconds the mixer FX fade out when their button goes off; 0 cuts them.
    pub fn set_mixer_fx_fade(&mut self, seconds: f32, out: &mut Vec<Command>) {
        if self.mixer_fx_fade != Some(seconds) {
            self.mixer_fx_fade = Some(seconds);
            out.push(Command::Fx(FxCommand::MixerFxFade(seconds)));
        }
    }

    pub fn set_mixer_fx_slots(&mut self, slots: [MixerFx; 4], out: &mut Vec<Command>) {
        if slots != self.mixer_fx_slots {
            self.mixer_fx_slots = slots;
            for i in 0..4 {
                if self.channels[i].fx > 0 {
                    self.fx_commands(i, out);
                }
            }
        }
    }

    pub fn mixer_fx(&self) -> [(u8, bool); 4] {
        self.channels.map(|c| (c.fx, c.filter_on))
    }

    pub fn default_knobs() -> fades_control::feedback::MixerKnobs {
        Self::new().knobs()
    }

    pub fn knobs(&self) -> fades_control::feedback::MixerKnobs {
        fades_control::feedback::MixerKnobs {
            fader: self.channels.map(|c| c.fader),
            gain: self.channels.map(|c| c.gain),
            eq: self.channels.map(|c| c.eq),
            kill: self.channels.map(|c| c.kill),
            filter: self.channels.map(|c| f32::midpoint(c.filter, 1.0)),
            crossfader: self.crossfader,
            master: self.master,
            cue_volume: self.cue_volume,
            cue_mix: self.cue_mix,
        }
    }

    fn fx_label(&self, i: usize) -> &'static str {
        match self.channels[i].fx {
            0 => "FLTR",
            n => self.mixer_fx_slots[usize::from(n - 1).min(3)].short(),
        }
    }

    pub fn all_commands(&self) -> Vec<Command> {
        let mut out = Vec::new();
        let mut send = |c: MixerCommand| out.push(Command::Mixer(c));
        for (i, c) in self.channels.iter().enumerate() {
            send(MixerCommand::Gain(i, gain_db(c.gain)));
            for (n, band) in BANDS.into_iter().enumerate() {
                send(MixerCommand::Eq(i, band, c.eq_sent(n)));
            }
            send(MixerCommand::Fader(i, c.fader));
            send(MixerCommand::Cue(i, c.cue));
            send(MixerCommand::Assign(i, c.assign));
            send(MixerCommand::Balance(i, c.balance));
            send(MixerCommand::Mute(i, c.mute));
        }
        send(MixerCommand::Crossfader(self.crossfader));
        send(MixerCommand::MasterBalance(self.master_balance));
        send(MixerCommand::CrossfaderCurve(self.curve));
        send(MixerCommand::MasterVolume(self.sent_master()));
        send(MixerCommand::CueMix(self.cue_mix));
        send(MixerCommand::CueVolume(self.cue_volume));
        send(MixerCommand::Dynamics(self.dynamics));
        send(MixerCommand::CompressorAmount(self.compressor_amount));
        for i in 0..4 {
            self.fx_commands(i, &mut out);
        }
        out.push(Command::Fx(FxCommand::MixerFxParameter(
            self.color_parameter,
        )));
        out
    }

    pub fn initial_commands(&self) -> Vec<Command> {
        self.channels
            .iter()
            .enumerate()
            .map(|(i, c)| Command::Mixer(MixerCommand::Assign(i, c.assign)))
            .collect()
    }

    /// What decides channel `i`'s heights.
    pub fn channel(&self, i: usize) -> Channel {
        let c = &self.channels[i];
        let stems = self.stems[i].is_some();
        let levels = match (stems, self.stem_levels[i]) {
            (true, StemLevels::Knobs) => Levels::StemKnobs,
            (true, StemLevels::Faders) => Levels::StemFaders,
            _ => Levels::Eq,
        };
        Channel {
            param: c.fx > 0 && self.mixer_fx_slots[usize::from(c.fx - 1).min(3)].is_color(),
            live: self.live[i],
            levels,
        }
    }

    /// What every channel shares.
    pub fn facts(&self) -> Facts {
        Facts {
            fx_units: self.fx_units,
            four_band: self.four_band,
        }
    }

    /// One row's mixer, laid out as the plan says (`row`): the strips
    /// centred, the crossfader under them in the last row.
    pub fn ui(
        &mut self,
        ui: &mut Ui,
        channels: &[usize],
        row: &RowMixer,
        state: &EngineState,
        (out, actions): (&mut Vec<Command>, &mut Vec<(Action, Trigger)>),
        menu: &mut StripMenu<'_>,
    ) -> Drawn {
        let mut send = |c: MixerCommand| out.push(Command::Mixer(c));
        let shapes: Vec<Channel> = channels.iter().map(|&i| self.channel(i)).collect();
        let tall = row.strip_height(&shapes, self.facts());
        let crossfader = if row.crossfader {
            mixer_layout::CROSSFADER
        } else {
            0.0
        };
        // The card's background opens the mixer's layout panel.
        let background = egui::UiBuilder::new()
            .id_salt(("mixer card", channels))
            .sense(egui::Sense::click());
        let scope = ui.scope_builder(background, |ui| {
            theme::card(&theme::get(ui.ctx())).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.set_min_height(row.room + crossfader);
                ui.spacing_mut().item_spacing.y = ROW_SPACING;
                let strips = ui
                    .horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        // The card is as wide as its strips: they start at its
                        // edge, never centred in spare room.
                        let left = ui.cursor().left();
                        for (n, &i) in channels.iter().enumerate() {
                            if n > 0 {
                                ui.add_space(STRIP_GAP);
                            }
                            if menu.folded[i] {
                                // A deck shown as its strip only: the strip's
                                // background opens the deck's menu.
                                let builder = egui::UiBuilder::new()
                                    .id_salt(("folded strip", i))
                                    .sense(egui::Sense::click());
                                let strip = ui
                                    .scope_builder(builder, |ui| {
                                        self.strip(ui, i, (row, tall), state, &mut send, actions);
                                    })
                                    .response;
                                crate::widgets::panel_menu(&strip, |ui| (menu.show)(i, ui));
                            } else {
                                self.strip(ui, i, (row, tall), state, &mut send, actions);
                            }
                        }
                        (left, ui.cursor().left())
                    })
                    .inner;
                let top = ui.min_rect().top();
                let strips = egui::Rect::from_x_y_ranges(strips.0..=strips.1, top..=top + tall);
                if row.crossfader {
                    self.crossfader_row(ui, &mut send);
                }
                strips
            })
        });
        crate::widgets::panel_menu(&scope.response, |ui| (menu.layout)(ui));
        let card = scope.inner;
        for i in 0..4 {
            if std::mem::take(&mut self.fx_dirty[i]) {
                self.fx_commands(i, out);
            }
        }
        if std::mem::take(&mut self.parameter_dirty) {
            out.push(Command::Fx(FxCommand::MixerFxParameter(
                self.color_parameter,
            )));
        }
        Drawn {
            card: card.response.rect,
            strips: card.inner,
        }
    }

    fn crossfader_row(&mut self, ui: &mut Ui, send: &mut impl FnMut(MixerCommand)) {
        {
            let strips = ui.min_rect().width();
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                let fader = Fader::new(&mut self.crossfader, 0.0..=1.0, 0.5, strips - 8.0)
                    .readout(|v| format!("< {:.0} · {:.0} >", (1.0 - v) * 100.0, v * 100.0))
                    .horizontal()
                    .no_ticks();
                let xf = ui.add_enabled(!self.lock.channel, fader);
                if xf.changed() {
                    send(MixerCommand::Crossfader(self.crossfader));
                }
            });
        }
    }

    /// The master level the engine applies.
    fn sent_master(&self) -> f32 {
        if self.hardware_main.on {
            1.0
        } else {
            self.master
        }
    }

    /// Follows whether the audio plays through a controller that sets the
    /// main level with its own MAIN knob.
    pub fn set_hardware_main(&mut self, on: bool, out: &mut Vec<Command>) {
        if self.hardware_main.on != on {
            self.hardware_main.on = on;
            out.push(Command::Mixer(MixerCommand::MasterVolume(
                self.sent_master(),
            )));
        }
    }

    /// `caption`: the name under the knob (none in the app's bar, where
    /// the knob is centred with the buttons around it).
    pub fn main_volume(&mut self, ui: &mut Ui, caption: knob::Caption, out: &mut Vec<Command>) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            if self.hardware_main.on {
                let mut shown = self.hardware_main.level;
                ui.add_enabled_ui(false, |ui| {
                    ui.add(
                        Knob::new(&mut shown, 0.0..=1.0, 0.8, "MAIN")
                            .arc(palette().text_dim)
                            .caption(caption),
                    );
                })
                .response
                .on_disabled_hover_text(tr("Set by the MAIN knob on the controller"));
                return;
            }
            let moved = ui
                .add_enabled_ui(!self.lock.master, |ui| {
                    ui.add(
                        Knob::new(&mut self.master, 0.0..=1.0, 0.8, "MAIN")
                            .arc(palette().text_dim)
                            .caption(caption),
                    )
                    .changed()
                })
                .inner;
            if moved {
                out.push(Command::Mixer(MixerCommand::MasterVolume(self.master)));
            }
        });
    }

    /// The master's dynamics button: a click for the next of off, limiter,
    /// compressor + limiter.
    pub fn dynamics(&mut self, ui: &mut Ui, state: &MixerState, out: &mut Vec<Command>) {
        let text = match self.dynamics {
            Dynamics::CompressorLimiter => "COMP+LIM",
            Dynamics::Limiter | Dynamics::Off => "LIMIT",
        };
        if ui
            .add(
                Button::new(text)
                    .lit(self.dynamics.limits())
                    .color(palette().lit)
                    .text_size(10.0)
                    .size(egui::vec2(DYNAMICS_WIDTH, 18.0)),
            )
            .on_hover_text(format!(
                "{} {:.1} dB · {} {:.1} dB",
                tr("Compressor"),
                state.compressor_db,
                tr("limiter"),
                state.limiter_db,
            ))
            .clicked()
        {
            self.dynamics = self.dynamics.next();
            out.push(Command::Mixer(MixerCommand::Dynamics(self.dynamics)));
        }
    }

    /// The master's dynamics in one slim line: how hard they work (a
    /// gain-reduction bar growing from the right up to 12 dB, orange for the
    /// compressor, red after it for the limiter), and a white mark for the
    /// compressor amount, dragged left (light) to right (strong) while the
    /// compressor is on; double-click for the default.
    pub fn dynamics_line(
        &mut self,
        ui: &mut Ui,
        state: &MixerState,
        (width, height): (f32, f32),
        out: &mut Vec<Command>,
    ) {
        let (bar, mut response) =
            ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click_and_drag());
        let p = palette();
        let compresses = self.dynamics.compresses();
        if compresses {
            // The mark is a threshold: to the left the compressor acts
            // sooner, so it is stronger.
            let mut threshold = threshold_of(self.compressor_amount);
            crate::toolkit::drag::interact(
                ui,
                &mut response,
                &mut threshold,
                &(0.0..=1.0),
                threshold_of(fades_engine::BUS_DEFAULT_AMOUNT),
                (bar.width(), crate::toolkit::drag::Axis::Horizontal),
            );
            self.compressor_amount = threshold_of(threshold);
            if response.changed() {
                out.push(Command::Mixer(MixerCommand::CompressorAmount(
                    self.compressor_amount,
                )));
            }
        }
        response.on_hover_text(tr(
            "Gain reduction; drag the mark: compressor threshold, left is stronger (double-click: default)",
        ));
        // No background: the line shows only while the dynamics work.
        let compressor = reduction_share(state.compressor_db);
        let total = reduction_share(state.compressor_db + state.limiter_db);
        // Reduction takes away from the level: it grows from the right
        // edge (0 dB) towards the left (12 dB).
        let part = |from: f32, to: f32| {
            egui::Rect::from_min_max(
                egui::pos2(bar.right() - bar.width() * to, bar.top()),
                egui::pos2(bar.right() - bar.width() * from, bar.bottom()),
            )
        };
        ui.painter()
            .rect_filled(part(0.0, compressor), 1.0, p.sound);
        ui.painter()
            .rect_filled(part(compressor, total), 1.0, p.danger);
        if compresses {
            let x = bar.left() + bar.width() * threshold_of(self.compressor_amount.clamp(0.0, 1.0));
            ui.painter().line_segment(
                [
                    egui::pos2(x, bar.top() - 1.0),
                    egui::pos2(x, bar.bottom() + 1.0),
                ],
                egui::Stroke::new(2.0, p.text),
            );
        }
    }

    pub fn status(&self) -> MixerStatus {
        MixerStatus {
            gain: self.channels.map(|c| c.gain),
            eq: self.channels.map(|c| c.eq),
            balance: self.channels.map(|c| c.balance),
            cue: self.channels.map(|c| c.cue),
            assign: self.channels.map(|c| assign_code(c.assign)),
            master_volume: self.master,
            cue_mix: self.cue_mix,
            cue_volume: self.cue_volume,
            fader: self.channels.map(|c| c.fader),
            filter: self.channels.map(|c| c.filter),
            filter_on: self.channels.map(|c| c.filter_on),
            fx: self.channels.map(|c| c.fx),
            kill: self.channels.map(|c| c.kill),
            mute: self.channels.map(|c| c.mute),
            crossfader: self.crossfader,
            master_balance: self.master_balance,
            limiter: self.dynamics.limits(),
            compressor: self.dynamics.compresses(),
            color_parameter: self.color_parameter,
            compressor_amount: self.compressor_amount,
        }
    }

    pub fn restore(&mut self, status: &MixerStatus) {
        for (i, c) in self.channels.iter_mut().enumerate() {
            c.gain = status.gain[i].clamp(0.0, 1.0);
            c.eq = status.eq[i].map(|v| v.clamp(0.0, 1.0));
            c.balance = status.balance[i].clamp(-1.0, 1.0);
            c.cue = status.cue[i];
            c.assign = assign_of(status.assign[i]);
            c.fader = status.fader[i].clamp(0.0, 1.0);
            c.filter = status.filter[i].clamp(-1.0, 1.0);
            c.filter_on = status.filter_on[i];
            c.fx = status.fx[i].min(4);
            c.kill = status.kill[i];
            c.mute = status.mute[i];
        }
        self.crossfader = status.crossfader.clamp(0.0, 1.0);
        self.master_balance = status.master_balance.clamp(-1.0, 1.0);
        self.dynamics = Dynamics::of(status.limiter, status.compressor);
        self.color_parameter = status.color_parameter.clamp(0.0, 1.0);
        self.compressor_amount = status.compressor_amount.clamp(0.0, 1.0);
        self.master = status.master_volume.clamp(0.0, 1.0);
        self.cue_mix = status.cue_mix.clamp(0.0, 1.0);
        self.cue_volume = status.cue_volume.clamp(0.0, 1.0);
    }

    pub fn crossfader(&self) -> f32 {
        self.crossfader
    }

    pub fn curve(&self) -> f32 {
        self.curve
    }

    pub fn set_curve(&mut self, curve: f32, out: &mut Vec<Command>) {
        self.curve = curve.clamp(0.0, 1.0);
        out.push(Command::Mixer(MixerCommand::CrossfaderCurve(self.curve)));
    }

    /// A channel: in the full and compact layouts two columns with the
    /// meter between them (gain, filter, FX routing, key and cue outside;
    /// EQ and the fader inside, next to the centre); in Mini four columns,
    /// the EQ, the fader with the meter, gain and FX, key and cue.
    fn strip(
        &mut self,
        ui: &mut Ui,
        i: usize,
        (row, tall): (&RowMixer, f32),
        state: &EngineState,
        send: &mut impl FnMut(MixerCommand),
        actions: &mut Vec<(Action, Trigger)>,
    ) {
        let level = [state.mixer.channel_peaks[i] * self.meter_gain];
        let compact = row.layout.compact();
        let side = row.side;
        // Under the EQ the fader takes all the room it leaves; beside the
        // EQ it runs the strip's height.
        let eq = mixer_layout::eq_height(row.layout, self.channel(i), self.facts());
        let under = (!side).then(|| row.fader_under(eq));
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = STRIP_SPACING;
            if row.layout == Layout::Mini {
                // The right channel mirrors the left one; the meter sits
                // on the fader's inner side.
                let right = i % 2 == 1;
                for column in mixer_layout::mini_columns(right) {
                    self.drawn_columns.push((i, column, ui.cursor().left()));
                    match column {
                        MiniColumn::Eq => self.levels_column(ui, i, (None, true), send, actions),
                        MiniColumn::Volume if right => {
                            meter(ui, &level, tall);
                            self.channel_fader(ui, i, row.fader, send);
                        }
                        MiniColumn::Volume => {
                            self.channel_fader(ui, i, row.fader, send);
                            meter(ui, &level, tall);
                        }
                        MiniColumn::GainFx => self.column(ui, |this, ui| {
                            this.gain_and_effects(ui, i, true, state, send, actions);
                        }),
                        MiniColumn::KeyCue => self.column(ui, |this, ui| {
                            this.key_and_cue(ui, i, true, state, send, actions);
                        }),
                    }
                }
            } else if i % 2 == 1 {
                if side {
                    self.channel_fader(ui, i, row.fader, send);
                }
                self.levels_column(ui, i, (under, compact), send, actions);
                meter(ui, &level, tall);
                self.outer_column(ui, i, compact, state, send, actions);
            } else {
                self.outer_column(ui, i, compact, state, send, actions);
                meter(ui, &level, tall);
                self.levels_column(ui, i, (under, compact), send, actions);
                if side {
                    self.channel_fader(ui, i, row.fader, send);
                }
            }
        });
    }

    /// A column of the strip, one knob wide.
    fn column(&mut self, ui: &mut Ui, add: impl FnOnce(&mut Self, &mut Ui)) {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = COLUMN_SPACING;
            add(self, ui);
        });
    }

    fn outer_column(
        &mut self,
        ui: &mut Ui,
        i: usize,
        compact: bool,
        state: &EngineState,
        send: &mut impl FnMut(MixerCommand),
        actions: &mut Vec<(Action, Trigger)>,
    ) {
        ui.vertical(|ui| {
            ui.set_width(column_width(compact));
            ui.spacing_mut().item_spacing.y = COLUMN_SPACING;
            self.gain_and_effects(ui, i, compact, state, send, actions);
            self.key_and_cue(ui, i, compact, state, send, actions);
        });
    }

    /// Gain, the filter or FX knob, and the FX routing.
    fn gain_and_effects(
        &mut self,
        ui: &mut Ui,
        i: usize,
        compact: bool,
        state: &EngineState,
        send: &mut impl FnMut(MixerCommand),
        actions: &mut Vec<(Action, Trigger)>,
    ) {
        ui.set_width(column_width(compact));
        self.gain(ui, i, compact, send);
        self.effect_knob(ui, i, compact);
        self.effect_rows(ui, (i, compact), state, actions);
    }

    /// The key (or a live strip's input), the cue and the crossfader side.
    fn key_and_cue(
        &mut self,
        ui: &mut Ui,
        i: usize,
        compact: bool,
        state: &EngineState,
        send: &mut impl FnMut(MixerCommand),
        actions: &mut Vec<(Action, Trigger)>,
    ) {
        ui.set_width(column_width(compact));
        if self.live[i] {
            self.input_row(ui, i, self.routing[i]);
        } else {
            key_row(ui, i, compact, state, actions);
        }
        self.cue_and_side(ui, i, send);
    }

    /// The EQ, or the stems, and the channel fader under them (unless it
    /// stands beside them).
    fn levels_column(
        &mut self,
        ui: &mut Ui,
        i: usize,
        (fader, compact): (Option<f32>, bool),
        send: &mut impl FnMut(MixerCommand),
        actions: &mut Vec<(Action, Trigger)>,
    ) {
        ui.vertical(|ui| {
            ui.set_width(column_width(compact));
            ui.spacing_mut().item_spacing.y = COLUMN_SPACING;
            let levels = self.stem_levels[i];
            let stems = self.stems[i].clone().filter(|_| levels != StemLevels::Deck);
            let bands = if self.four_band { 4 } else { 3 };
            match (&stems, levels) {
                (Some(s), StemLevels::Faders) => stem_faders(ui, i, (compact, bands), s, actions),
                (Some(s), _) => stem_knobs(ui, i, compact, s, actions),
                (None, _) => self.eq(ui, i, compact, send),
            }
            if let Some(length) = fader {
                ui.add_space(FADER_GAP - COLUMN_SPACING);
                ui.vertical_centered(|ui| self.channel_fader(ui, i, length, send));
            }
        });
    }

    fn channel_fader(
        &mut self,
        ui: &mut Ui,
        i: usize,
        length: f32,
        send: &mut impl FnMut(MixerCommand),
    ) {
        let lock = self.lock;
        let c = &mut self.channels[i];
        let moved = ui
            .add_enabled_ui(!lock.channel, |ui| {
                let f = Fader::new(&mut c.fader, 0.0..=1.0, 1.0, length)
                    .readout(|v| value::gain(fader_gain(v)))
                    .lit(palette().lit)
                    .no_ticks();
                ui.add(f).changed()
            })
            .inner;
        if moved {
            send(MixerCommand::Fader(i, c.fader));
        }
    }

    fn gain(&mut self, ui: &mut Ui, i: usize, compact: bool, send: &mut impl FnMut(MixerCommand)) {
        let lock = self.lock;
        let c = &mut self.channels[i];
        let gain = c.gain;
        let knob = mixer_knob(&mut c.gain, 0.0..=1.0, 0.5, "GAIN", compact)
            .arc(palette().lit)
            .readout(|v| value::decibels(gain_db(v)))
            .steps(gain_step);
        if ui.add(knob).changed() {
            if lock.eq_gain {
                c.gain = gain;
            } else {
                send(MixerCommand::Gain(i, gain_db(c.gain)));
            }
        }
    }

    fn eq(&mut self, ui: &mut Ui, i: usize, compact: bool, send: &mut impl FnMut(MixerCommand)) {
        let lock = self.lock;
        let bands: &[(Band, &str)] = if self.four_band {
            &[
                (Band::High, "HI"),
                (Band::Mid, "MID"),
                (Band::MidLow, "MID LO"),
                (Band::Low, "LO"),
            ]
        } else {
            &[(Band::High, "HI"), (Band::Mid, "MID"), (Band::Low, "LO")]
        };
        let c = &mut self.channels[i];
        for &(band, label) in bands {
            let n = band as usize;
            let hint = format!("Kill {label}");
            let (knob_moved, dot_clicked, _) = ui
                .add_enabled_ui(!lock.eq_gain, |ui| {
                    knob_dot(
                        ui,
                        (compact, None),
                        (&mut c.eq[n], 0.0..=1.0, 0.5, label),
                        (c.kill[n], palette().danger, &hint),
                        Units {
                            readout: Some(|v| value::gain(eq_gain(v))),
                            step: Some(eq_step),
                        },
                    )
                })
                .inner;
            if dot_clicked {
                c.kill[n] = !c.kill[n];
            }
            if knob_moved || dot_clicked {
                send(MixerCommand::Eq(i, band, c.eq_sent(n)));
            }
        }
    }

    /// The filter or mixer effect knob, and the colour effect's parameter.
    fn effect_knob(&mut self, ui: &mut Ui, i: usize, compact: bool) {
        let label = self.fx_label(i);
        let names: [&str; 5] = std::array::from_fn(|n| match n {
            0 => "Filter",
            n => self.mixer_fx_slots[n - 1].short(),
        });
        let color = self.channels[i].fx > 0
            && self.mixer_fx_slots[usize::from(self.channels[i].fx - 1).min(3)].is_color();
        let lock = self.lock;
        let c = &mut self.channels[i];
        let ((knob_moved, dot_clicked), picked) = ui
            .add_enabled_ui(!lock.fx, |ui| {
                fx_knob(
                    ui,
                    compact,
                    &mut c.filter,
                    label,
                    (c.filter_on, c.fx, names),
                )
            })
            .inner;
        if knob_moved {
            c.turn_filter(c.filter);
        }
        if dot_clicked {
            c.filter_on = !c.filter_on;
        }
        if let Some(fx) = picked {
            c.fx = fx;
        }
        if color {
            let knob = mixer_knob(&mut self.color_parameter, 0.0..=1.0, 0.5, "PARAM", compact)
                .arc(palette().sound);
            let moved = ui
                .add(knob)
                .on_hover_text(tr("Color FX parameter"))
                .changed();
            self.parameter_dirty |= moved;
        }
        self.fx_dirty[i] |= knob_moved || dot_clicked || picked.is_some();
    }

    /// The switch for where the stem volumes are set (when the track has
    /// stems; otherwise its room stays empty, so the strips line up), and
    /// the FX unit routing.
    fn effect_rows(
        &mut self,
        ui: &mut Ui,
        (i, compact): (usize, bool),
        state: &EngineState,
        actions: &mut Vec<(Action, Trigger)>,
    ) {
        let width = ui.available_width();
        if self.stems[i].is_some() {
            let levels = self.stem_levels[i];
            let button = ui
                .add(
                    Button::new("STEM")
                        .lit(levels != StemLevels::Deck)
                        .text_size(9.5)
                        .size(egui::vec2(width, STEM_SWITCH)),
                )
                .on_hover_text(tr(levels.hint()));
            if button.clicked() {
                self.stem_levels[i] = levels.next();
            }
            button.context_menu(|ui| {
                for choice in StemLevels::ALL {
                    if crate::widgets::choice(ui, levels == choice, tr(choice.name())).clicked() {
                        self.stem_levels[i] = choice;
                        ui.close();
                    }
                }
            });
        } else {
            ui.allocate_space(egui::vec2(width, STEM_SWITCH));
        }
        self.drawn_routing[i] = Some(ui.cursor().top());
        let assigned: Vec<bool> = (0..self.fx_units).map(|u| state.fx.assign[i][u]).collect();
        let row = egui::vec2(width, ROUTING_ROW);
        let centred = egui::Layout::left_to_right(egui::Align::Center);
        ui.allocate_ui_with_layout(row, centred, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            // Centred under the knobs.
            let knob = knob::width(diameter(compact));
            ui.add_space(((knob - widgets::TOGGLE_GRID_WIDTH) / 2.0).max(0.0));
            if let Some(unit) =
                widgets::toggle_grid(ui, &assigned, palette().sound, "Route through FX unit")
            {
                actions.push((Action::FxAssign { channel: i, unit }, Trigger::Press));
            }
        });
    }

    /// The headphone cue and the crossfader side.
    fn cue_and_side(&mut self, ui: &mut Ui, i: usize, send: &mut impl FnMut(MixerCommand)) {
        let c = &mut self.channels[i];
        ui.add_space(CUE_SPACE);
        // CUE, and the crossfader side under it, about as wide as a knob.
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = COLUMN_SPACING;
            let half = egui::vec2(CUE_WIDTH.min(ui.available_width()), CUE_BUTTON);
            if ui
                .add(
                    Button::icon(crate::toolkit::button::Icon::Headphones)
                        .lit(c.cue)
                        .size(half),
                )
                .on_hover_text(tr("Headphone cue"))
                .clicked()
            {
                c.cue = !c.cue;
                send(MixerCommand::Cue(i, c.cue));
            }
            let side = ui
                .add(
                    Button::new(side_label(c.assign))
                        .lit(c.assign != Assign::Thru)
                        .size(half),
                )
                .on_hover_text(tr(
                    "Crossfader side: left, right or none (click: next, right-click: choose)",
                ));
            let mut picked = side.clicked().then(|| next_side(c.assign));
            side.context_menu(|ui| {
                for assign in [Assign::A, Assign::B, Assign::Thru] {
                    if crate::widgets::choice(ui, c.assign == assign, tr(side_name(assign)))
                        .clicked()
                    {
                        picked = Some(assign);
                        ui.close();
                    }
                }
            });
            if let Some(assign) = picked {
                c.assign = assign;
                send(MixerCommand::Assign(i, assign));
            }
        });
    }
}

impl MixerView {
    /// A live strip's input: the pair feeding it; a click lists the pairs.
    fn input_row(&mut self, ui: &mut Ui, i: usize, routing: Option<(u16, u16)>) {
        let width = ui.available_width();
        let name = egui::vec2(width, LIVE_LABEL);
        let left = egui::Layout::left_to_right(egui::Align::Center);
        ui.allocate_ui_with_layout(name, left, |ui| {
            ui.set_min_height(LIVE_LABEL);
            ui.label(
                RichText::new(format!("{} {}", tr("LIVE"), fades_control::deck_letter(i)))
                    .size(9.0)
                    .strong()
                    .color(palette().text),
            );
        });
        let button = ui
            .add(
                Button::new(&input_label(routing))
                    .lit(routing.is_some())
                    .size(egui::vec2(width, INPUT_BUTTON)),
            )
            .on_hover_text(tr("The audio input this channel plays (click to change)"));
        let mut picked = None;
        egui::Popup::menu(&button).show(|ui| {
            for choice in input_choices(self.inputs) {
                if crate::widgets::choice(ui, routing == choice, input_label(choice)).clicked() {
                    picked = Some(choice);
                    ui.close();
                }
            }
        });
        if let Some(choice) = picked {
            self.picked_input = Some((i, choice));
        }
    }
}

/// Turning the filter / FX knob switches it on, and back to the middle
/// switches it off, on screen and from a controller alike. The middle is
/// where the filter is off (its dead zone).
fn on_after_turn(value: f32) -> bool {
    filter_setting(value) != FilterSetting::Off
}

/// How far left of a knob's ring its lamp sits.
const DOT_CLEAR: f32 = 1.0;

/// The master's dynamics button: as wide as its longest label.
pub const DYNAMICS_WIDTH: f32 = 58.0;

/// The share of the dynamics bar lit for a gain change in dB (negative
/// when the sound is turned down): full at 12 dB of reduction.
fn reduction_share(db: f32) -> f32 {
    (-db / 12.0).clamp(0.0, 1.0)
}

/// The input pairs a live strip can play: none, then 1-2, 3-4…
fn input_choices(inputs: u16) -> Vec<Option<(u16, u16)>> {
    std::iter::once(None)
        .chain((0..inputs / 2).map(|n| Some((2 * n, 2 * n + 1))))
        .collect()
}

fn input_label(routing: Option<(u16, u16)>) -> String {
    match routing {
        None => "—".to_owned(),
        Some((l, r)) if l == r => format!("IN {}", l + 1),
        Some((l, r)) => format!("IN {}-{}", l + 1, r + 1),
    }
}

/// The crossfader side after a click: A, then B, then none.
fn next_side(assign: Assign) -> Assign {
    match assign {
        Assign::A => Assign::B,
        Assign::B => Assign::Thru,
        Assign::Thru => Assign::A,
    }
}

/// Width of the CUE and crossfader side buttons.
const CUE_WIDTH: f32 = 30.0;

fn side_label(assign: Assign) -> &'static str {
    match assign {
        Assign::A => "<",
        Assign::B => ">",
        Assign::Thru => "·",
    }
}

fn side_name(assign: Assign) -> &'static str {
    match assign {
        Assign::A => "Left side",
        Assign::B => "Right side",
        Assign::Thru => "Not on the crossfader",
    }
}

fn key_row(
    ui: &mut Ui,
    i: usize,
    compact: bool,
    state: &EngineState,
    actions: &mut Vec<(Action, Trigger)>,
) {
    let deck = state.decks.get(i);
    let mut key = deck.map_or(0.0, |d| d.key_adjust / MAX_KEY_ADJUST);
    let keylock = deck.is_some_and(|d| d.keylock);
    let (moved, clicked, _) = knob_dot(
        ui,
        (compact, Some(palette().lit)),
        (&mut key, -1.0..=1.0, 0.0, "KEY"),
        (keylock, palette().lit, "Keylock"),
        Units {
            readout: Some(|v| format!("{:+.1} st", v * MAX_KEY_ADJUST)),
            step: Some(key_step),
        },
    );
    if moved {
        let set = Trigger::Set(f32::midpoint(key, 1.0));
        actions.push((Action::KeyAdjust { deck: i }, set));
    }
    if clicked {
        actions.push((Action::Keylock { deck: i }, Trigger::Press));
    }
}

/// The four stem volumes in place of the EQ; the dot beside each mutes
/// its stem.
fn stem_knobs(
    ui: &mut Ui,
    deck: usize,
    compact: bool,
    stems: &[crate::screen::StemOverlay; 4],
    actions: &mut Vec<(Action, Trigger)>,
) {
    // A column: the vocals on top, the drums at the bottom.
    for stem in crate::stems::display_order().into_iter().rev() {
        let s = &stems[stem];
        let name = crate::stems::short_name(&s.name);
        let mut volume = s.volume;
        let colour = if s.muted {
            palette().text_dim
        } else {
            s.colour
        };
        let hint = format!("{} {}", tr("Mute"), s.name);
        let (moved, muted, _) = knob_dot(
            ui,
            (compact, Some(colour)),
            (&mut volume, 0.0..=1.0, 1.0, &name),
            (s.muted, s.colour, &hint),
            Units {
                readout: None,
                step: None,
            },
        );
        let part = |part| Action::Stem { deck, stem, part };
        if moved {
            actions.push((part(StemPart::Volume), Trigger::Set(volume)));
        }
        if muted {
            actions.push((part(StemPart::Mute), Trigger::Press));
        }
    }
}

/// The four stem volumes as thin faders side by side, as tall as the EQ
/// they replace; the button under each mutes its stem.
fn stem_faders(
    ui: &mut Ui,
    deck: usize,
    (compact, bands): (bool, u8),
    stems: &[crate::screen::StemOverlay; 4],
    actions: &mut Vec<(Action, Trigger)>,
) {
    let mute = 16.0;
    let height = (knob_row(compact) + 2.0) * f32::from(bands) - mute - 4.0;
    let gap = 3.0;
    let width = (column_width(compact) - 3.0 * gap) / 4.0;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(gap, 2.0);
        // Side by side: the drums on the left.
        for stem in crate::stems::display_order() {
            let s = &stems[stem];
            let part = |part| Action::Stem { deck, stem, part };
            let colour = if s.muted {
                palette().text_dim
            } else {
                s.colour
            };
            ui.vertical(|ui| {
                let mut volume = s.volume;
                let level = Level::new(&mut volume, 1.0, colour, egui::vec2(width, height));
                if ui.add(level).on_hover_text(&s.name).changed() {
                    actions.push((part(StemPart::Volume), Trigger::Set(volume)));
                }
                let letter: String = s.name.chars().take(1).collect::<String>().to_uppercase();
                if ui
                    .add(
                        Button::new(&letter)
                            .lit(!s.muted)
                            .color(s.colour)
                            .text_size(9.5)
                            .size(egui::vec2(width, mute)),
                    )
                    .on_hover_text(format!("{} {}", tr("Mute"), s.name))
                    .clicked()
                {
                    actions.push((part(StemPart::Mute), Trigger::Press));
                }
            });
        }
    });
}

/// Where a channel with stems sets their volumes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StemLevels {
    /// In the deck's stem lanes; the mixer keeps its EQ.
    Deck,
    /// Four knobs in place of the EQ.
    Knobs,
    /// Four thin faders in place of the EQ.
    Faders,
}

impl StemLevels {
    const ALL: [Self; 3] = [Self::Deck, Self::Knobs, Self::Faders];

    fn name(self) -> &'static str {
        match self {
            Self::Deck => "Stem volumes in the deck",
            Self::Knobs => "Stem volumes as knobs",
            Self::Faders => "Stem volumes as faders",
        }
    }

    /// The next way, for the switch that cycles through them.
    fn next(self) -> Self {
        match self {
            Self::Deck => Self::Knobs,
            Self::Knobs => Self::Faders,
            Self::Faders => Self::Deck,
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::Deck => "Stem volumes in the deck. Click: as knobs here. Right-click: choose",
            Self::Knobs => "Stem volumes as knobs. Click: as faders here. Right-click: choose",
            Self::Faders => "Stem volumes as faders. Click: back to the EQ. Right-click: choose",
        }
    }
}

/// The filter as it sounds: `OFF`, `LP 1.2 kHz`, `HP 300 Hz`.
fn filter_text(knob: f32) -> String {
    match filter_setting(knob) {
        FilterSetting::Off => "OFF".to_owned(),
        FilterSetting::LowPass(hz) => format!("LP {}", value::hertz(hz)),
        FilterSetting::HighPass(hz) => format!("HP {}", value::hertz(hz)),
    }
}

/// The filter or mixer effect knob; a click on its name picks the next
/// effect.
fn fx_knob(
    ui: &mut Ui,
    compact: bool,
    value: &mut f32,
    label: &str,
    (on, fx, names): (bool, u8, [&str; 5]),
) -> ((bool, bool), Option<u8>) {
    let filter = fx == 0;
    let colour = palette().sound;
    let (moved, dot, knob) = knob_dot(
        ui,
        (compact, Some(colour)),
        (value, -1.0..=1.0, 0.0, label),
        (on, colour, "Filter / mixer FX on / off"),
        Units {
            readout: filter.then_some(filter_text as fn(f32) -> String),
            step: None,
        },
    );
    let name_height = caption(compact).size().1;
    let name = egui::Rect::from_min_max(
        egui::pos2(knob.left(), knob.bottom() - name_height),
        knob.max,
    );
    let pick = ui
        .interact(
            name,
            ui.auto_id_with(("pick fx", label)),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tr("Filter or mixer FX 1–4: click to choose"));
    // A small arrow after the name: it opens a list.
    let (text_size, _) = caption(compact).size();
    let text_width = ui
        .painter()
        .layout_no_wrap(
            label.to_owned(),
            egui::FontId::proportional(text_size),
            palette().text,
        )
        .size()
        .x;
    let tip = egui::pos2(
        name.center().x + text_width / 2.0 + 5.0,
        name.center().y + 1.5,
    );
    ui.painter().add(egui::Shape::convex_polygon(
        vec![
            tip,
            tip + egui::vec2(-3.0, -4.0),
            tip + egui::vec2(3.0, -4.0),
        ],
        palette().text_dim,
        egui::Stroke::NONE,
    ));
    let mut picked = None;
    let mut list = |ui: &mut Ui| {
        for (n, name) in (0u8..).zip(names) {
            if crate::widgets::choice(ui, fx == n, tr(name)).clicked() {
                picked = Some(n);
                ui.close();
            }
        }
    };
    // One list for both buttons: a second menu on the same name would close
    // it again in the frame it opens.
    let open = (pick.clicked() || pick.secondary_clicked()).then_some(egui::SetOpenCommand::Toggle);
    egui::Popup::menu(&pick).open_memory(open).show(&mut list);
    ((moved, dot), picked)
}

/// A mixer knob, its name under it.
fn mixer_knob<'a>(
    value: &'a mut f32,
    range: std::ops::RangeInclusive<f32>,
    default: f32,
    label: &'a str,
    compact: bool,
) -> Knob<'a> {
    Knob::new(value, range, default, label)
        .caption(caption(compact))
        .diameter(diameter(compact))
}

/// A knob with a small switch beside it, level with the knob's centre.
fn knob_dot(
    ui: &mut Ui,
    (compact, arc): (bool, Option<eframe::egui::Color32>),
    (value, range, default, label): (&mut f32, std::ops::RangeInclusive<f32>, f32, &str),
    (on, color, hint): (bool, eframe::egui::Color32, &str),
    units: Units,
) -> (bool, bool, egui::Rect) {
    let mut knob = mixer_knob(value, range, default, label, compact);
    if let Some(step) = units.step {
        knob = knob.steps(step);
    }
    if let Some(readout) = units.readout {
        knob = knob.readout(readout);
    }
    if let Some(arc) = arc {
        knob = knob.arc(arc);
    }
    let knob = ui.add(knob);
    // On the name's line, at the ring's left edge, as a lamp beside it (the
    // right side stays free for the arrow after a name that opens a list).
    let ring_left = knob.rect.center().x - diameter(compact) / 2.0;
    let line = knob.rect.bottom() - caption(compact).size().1 / 2.0;
    let place = egui::Rect::from_center_size(
        egui::pos2(ring_left - DOT_CLEAR, line),
        egui::Vec2::splat(widgets::DOT),
    );
    let dot = widgets::dot_at(ui, place, on, color, hint).clicked();
    (knob.changed(), dot, knob.rect)
}

const STEP: f32 = fades_control::RELATIVE_STEP;

impl MixerView {
    fn apply_mixer_fx(&mut self, action: Action, trigger: Trigger, out: &mut Vec<Command>) -> bool {
        match action {
            Action::MixerFxOn { channel } if channel < 4 => match trigger {
                Trigger::Press => {
                    let picked = self.held_select.as_mut().map(|(slot, taken)| {
                        *taken = true;
                        self.channels[channel].fx = *slot;
                    });
                    self.held_on[channel] = Some(picked.is_some());
                    if picked.is_some() {
                        self.fx_commands(channel, out);
                    }
                }
                Trigger::Release => {
                    let picked = self.held_on[channel].take();
                    if picked == Some(false) {
                        self.channels[channel].filter_on = !self.channels[channel].filter_on;
                        self.fx_commands(channel, out);
                    }
                }
                // A latched switch on the controller says where it is.
                Trigger::Set(v) => {
                    self.channels[channel].filter_on = v > 0.5;
                    self.fx_commands(channel, out);
                }
                _ => {}
            },
            Action::MixerFxNext if trigger == Trigger::Press => {
                let next = (self.channels[0].fx + 1) % 5;
                for i in 0..4 {
                    self.channels[i].fx = next;
                    self.fx_commands(i, out);
                }
            }
            Action::ChannelFxSelect { channel, slot } if channel < 4 && slot <= 4 => {
                if trigger == Trigger::Press {
                    self.channels[channel].fx = slot as u8;
                    self.fx_commands(channel, out);
                }
            }
            Action::MixerFxSelect { slot } if slot <= 4 => {
                let slot = slot as u8;
                match trigger {
                    Trigger::Press => {
                        let held: Vec<usize> =
                            (0..4).filter(|&i| self.held_on[i].is_some()).collect();
                        for &i in &held {
                            self.held_on[i] = Some(true);
                            self.channels[i].fx = slot;
                            self.fx_commands(i, out);
                        }
                        self.held_select = Some((slot, !held.is_empty()));
                    }
                    Trigger::Release => {
                        if let Some((held, taken)) = self.held_select.take()
                            && held == slot
                            && !taken
                        {
                            for i in 0..4 {
                                self.channels[i].fx = slot;
                                self.fx_commands(i, out);
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => return false,
        }
        true
    }

    fn apply_balance_mute(
        &mut self,
        action: Action,
        trigger: Trigger,
        out: &mut Vec<Command>,
    ) -> bool {
        let mut send = |c: MixerCommand| out.push(Command::Mixer(c));
        match action {
            Action::Balance { channel } if channel < 4 => {
                let knob = f32::midpoint(self.channels[channel].balance, 1.0);
                if let Some(v) = level(knob, trigger) {
                    self.channels[channel].balance = v * 2.0 - 1.0;
                    send(MixerCommand::Balance(channel, v * 2.0 - 1.0));
                }
            }
            Action::MasterBalance => {
                if let Some(v) = level(f32::midpoint(self.master_balance, 1.0), trigger) {
                    self.master_balance = v * 2.0 - 1.0;
                    send(MixerCommand::MasterBalance(self.master_balance));
                }
            }
            Action::Mute { channel } if channel < 4 && trigger == Trigger::Press => {
                self.channels[channel].mute = !self.channels[channel].mute;
                send(MixerCommand::Mute(channel, self.channels[channel].mute));
            }
            _ => return false,
        }
        true
    }

    /// A press flips the band's cut; a switch sets it.
    fn apply_kill(&mut self, action: Action, trigger: Trigger, out: &mut Vec<Command>) -> bool {
        let Action::EqKill { channel, band } = action else {
            return false;
        };
        let Some(c) = self.channels.get_mut(channel).filter(|_| band < 4) else {
            return false;
        };
        let kill = match trigger {
            Trigger::Press => !c.kill[band],
            Trigger::Set(v) => v > 0.5,
            _ => return true,
        };
        c.kill[band] = kill;
        out.push(Command::Mixer(MixerCommand::Eq(
            channel,
            BANDS[band],
            c.eq_sent(band),
        )));
        true
    }

    /// Channel `channel`'s EQ back to neutral: every band at its middle,
    /// no cut. The gain and the filter stay; a locked EQ stays too.
    pub fn reset_eq(&mut self, channel: usize, out: &mut Vec<Command>) {
        let Some(c) = self
            .channels
            .get_mut(channel)
            .filter(|_| !self.lock.eq_gain)
        else {
            return;
        };
        let neutral = ChannelControls::default();
        c.eq = neutral.eq;
        c.kill = neutral.kill;
        for (n, band) in BANDS.into_iter().enumerate() {
            out.push(Command::Mixer(MixerCommand::Eq(
                channel,
                band,
                c.eq_sent(n),
            )));
        }
    }

    pub fn apply(&mut self, action: Action, trigger: Trigger, out: &mut Vec<Command>) -> bool {
        let action = if action == Action::HardwareMasterVolume {
            if let Some(v) = level(self.hardware_main.level, trigger) {
                self.hardware_main.level = v;
            }
            if self.hardware_main.on {
                return true;
            }
            Action::MasterVolume
        } else {
            action
        };
        if self.lock.locks(action) {
            return true;
        }
        if action == Action::MasterVolume && self.hardware_main.on {
            if let Some(v) = level(self.master, trigger) {
                self.master = v;
            }
            return true;
        }
        self.apply_kill(action, trigger, out) || self.apply_unlocked(action, trigger, out)
    }

    fn apply_unlocked(&mut self, action: Action, trigger: Trigger, out: &mut Vec<Command>) -> bool {
        if self.apply_mixer_fx(action, trigger, out)
            || self.apply_balance_mute(action, trigger, out)
        {
            return true;
        }
        let mut send = |c: MixerCommand| out.push(Command::Mixer(c));
        match action {
            Action::Volume { channel } if channel < 4 => {
                if let Some(v) = level(self.channels[channel].fader, trigger) {
                    self.channels[channel].fader = v;
                    send(MixerCommand::Fader(channel, v));
                }
            }
            Action::Gain { channel } if channel < 4 => {
                if let Some(v) = level(self.channels[channel].gain, trigger) {
                    self.channels[channel].gain = v;
                    send(MixerCommand::Gain(channel, gain_db(v)));
                }
            }
            Action::Eq { channel, band } if channel < 4 && band < 4 => {
                if let Some(v) = level(self.channels[channel].eq[band], trigger) {
                    self.channels[channel].eq[band] = v;
                    let sent = self.channels[channel].eq_sent(band);
                    let band = BANDS[band];
                    send(MixerCommand::Eq(channel, band, sent));
                }
            }
            Action::Filter { channel } if channel < 4 => {
                let knob = f32::midpoint(self.channels[channel].filter, 1.0);
                if let Some(v) = level(knob, trigger) {
                    self.channels[channel].turn_filter(v * 2.0 - 1.0);
                    self.fx_commands(channel, out);
                }
            }
            Action::MonitorCue { channel } if channel < 4 => {
                if let Some(on) = latch(self.channels[channel].cue, trigger) {
                    self.channels[channel].cue = on;
                    send(MixerCommand::Cue(channel, on));
                }
            }
            Action::Crossfader => {
                if let Some(v) = level(self.crossfader, trigger) {
                    self.crossfader = v;
                    send(MixerCommand::Crossfader(v));
                }
            }
            Action::XfaderAssign { channel } if channel < 4 => {
                if let Trigger::Set(v) = trigger {
                    let assign = match v {
                        v if v < 0.25 => Assign::B,
                        v if v < 0.75 => Assign::Thru,
                        _ => Assign::A,
                    };
                    self.channels[channel].assign = assign;
                    send(MixerCommand::Assign(channel, assign));
                }
            }
            Action::XfaderSide { channel, right } if channel < 4 => {
                let side = if right { Assign::B } else { Assign::A };
                let current = self.channels[channel].assign;
                let on = match trigger {
                    Trigger::Press => current != side,
                    Trigger::Set(v) => v > 0.5,
                    _ => return true,
                };
                let assign = side_assign(current, side, on);
                self.channels[channel].assign = assign;
                send(MixerCommand::Assign(channel, assign));
            }
            Action::XfaderCurve => {
                if let Trigger::Set(v) = trigger {
                    self.curve = match v {
                        v if v < 0.25 => 1.0,
                        v if v < 0.75 => 0.0,
                        _ => 0.5,
                    };
                    send(MixerCommand::CrossfaderCurve(self.curve));
                }
            }
            Action::MasterVolume => {
                if let Some(v) = level(self.master, trigger) {
                    self.master = v;
                    send(MixerCommand::MasterVolume(v));
                }
            }
            Action::CueVolume => {
                if let Some(v) = level(self.cue_volume, trigger) {
                    self.cue_volume = v;
                    send(MixerCommand::CueVolume(v));
                }
            }
            Action::CueMix => {
                if let Some(v) = level(self.cue_mix, trigger) {
                    self.cue_mix = v;
                    send(MixerCommand::CueMix(v));
                }
            }
            _ => return false,
        }
        true
    }
}

/// Where the compressor's threshold mark sits on the gain reduction line
/// (0 = left, 1 = right) for `amount` (0 = light, 1 = strong); the same
/// rule turns a mark position back into an amount.
fn threshold_of(amount: f32) -> f32 {
    1.0 - amount
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stronger_compressor_puts_its_threshold_mark_further_left() {
        assert!(threshold_of(0.9) < threshold_of(0.1));
        assert!(
            (threshold_of(threshold_of(0.3)) - 0.3).abs() < 1e-6,
            "and back"
        );
    }

    fn db_of_eq(knob: f32) -> f32 {
        20.0 * eq_gain(knob).log10()
    }

    /// One frame of an effect knob, with the pointer there, pressed or not.
    fn effect_frame(ctx: &egui::Context, press: Option<(egui::Pos2, bool)>) -> egui::Rect {
        let mut events = Vec::new();
        if let Some((at, pressed)) = press {
            events.push(egui::Event::PointerMoved(at));
            events.push(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        let input = egui::RawInput {
            events,
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(300.0, 300.0),
            )),
            ..Default::default()
        };
        let mut rect = egui::Rect::NOTHING;
        let mut output = ctx.run_ui(input, |ui| {
            let mut value = 0.0;
            let names = ["FLTR", "FX 1", "FX 2", "FX 3", "FX 4"];
            rect = ui
                .scope(|ui| fx_knob(ui, false, &mut value, "FLTR", (false, 0, names)))
                .response
                .rect;
        });
        output.textures_delta.clear();
        rect
    }

    #[test]
    fn clicking_the_effect_name_opens_its_list() {
        let ctx = egui::Context::default();
        let knob = effect_frame(&ctx, None);
        assert!(!egui::Popup::is_any_open(&ctx));
        let name = egui::pos2(
            knob.center().x,
            knob.bottom() - caption(false).size().1 / 2.0,
        );
        effect_frame(&ctx, Some((name, false)));
        effect_frame(&ctx, Some((name, true)));
        effect_frame(&ctx, Some((name, false)));
        effect_frame(&ctx, None);
        assert!(egui::Popup::is_any_open(&ctx), "the list opens");
    }

    #[test]
    fn turning_the_filter_knob_switches_it() {
        assert!(!on_after_turn(0.0), "back in the middle: off");
        assert!(!on_after_turn(0.004));
        // A controller's middle (64 of 0..127) is in the dead zone too.
        assert!(!on_after_turn(64.0 / 127.0 * 2.0 - 1.0) && !on_after_turn(-0.015));
        assert!(on_after_turn(0.03) && on_after_turn(-0.3), "either way: on");
    }

    #[test]
    fn a_controller_filter_knob_switches_the_filter_at_the_middle() {
        let mut m = MixerView::new();
        let mut out = Vec::new();
        let filter = Action::Filter { channel: 2 };
        m.apply(filter, Trigger::Set(0.2), &mut out);
        let fx_on = |out: &[Command], on| {
            out.iter()
                .any(|c| matches!(c, Command::Fx(FxCommand::MixerFxOn(2, o)) if *o == on))
        };
        assert!(m.status().filter_on[2], "turned away: on");
        assert!(fx_on(&out, true), "{out:?}");
        out.clear();
        m.apply(filter, Trigger::Set(64.0 / 127.0), &mut out);
        assert!(!m.status().filter_on[2], "back in the middle: off");
        assert!(fx_on(&out, false), "{out:?}");
        assert!(mixer(&out).contains(&MixerCommand::Filter(2, 0.0)));
        m.apply(filter, Trigger::Delta(4.0), &mut out);
        assert!(m.status().filter_on[2], "an encoder turned away: on");
    }

    #[test]
    fn the_limiter_bar_fills_with_the_reduction() {
        assert!(reduction_share(0.0).abs() < f32::EPSILON);
        assert!((reduction_share(-6.0) - 0.5).abs() < 1e-6);
        assert!((reduction_share(-30.0) - 1.0).abs() < f32::EPSILON);
        assert!(reduction_share(1.0).abs() < f32::EPSILON, "no boost shown");
    }

    #[test]
    fn live_strips_offer_none_and_each_stereo_pair() {
        assert_eq!(input_choices(4), vec![None, Some((0, 1)), Some((2, 3))]);
        assert_eq!(input_choices(1), vec![None]);
        assert_eq!(input_label(Some((2, 3))), "IN 3-4");
        assert_eq!(input_label(Some((4, 4))), "IN 5");
        assert_eq!(input_label(None), "—");
    }

    #[test]
    fn the_side_button_cycles_a_b_none() {
        assert_eq!(next_side(Assign::Thru), Assign::A);
        assert_eq!(next_side(Assign::A), Assign::B);
        assert_eq!(next_side(Assign::B), Assign::Thru);
    }

    #[test]
    fn steps_land_on_whole_units() {
        assert!(
            (gain_db(gain_step(0.5, true)) - 1.0).abs() < 0.01,
            "gain +1 dB from 0 dB"
        );
        assert!((gain_db(gain_step(gain_knob(-2.4), false)) + 3.0).abs() < 0.01);
        assert!(
            (db_of_eq(eq_step(0.5, true)) - 1.0).abs() < 0.01,
            "EQ +1 dB"
        );
        assert!(
            (db_of_eq(eq_step(0.5, false)) + 1.0).abs() < 0.01,
            "EQ -1 dB"
        );
        assert!(
            (db_of_eq(eq_step(0.0, true)) + 30.0).abs() < 0.01,
            "up from silence"
        );
        assert!(
            (key_step(0.0, true) * MAX_KEY_ADJUST - 1.0).abs() < 1e-5,
            "+1 semitone"
        );
        assert!((key_step(1.5 / MAX_KEY_ADJUST, false) * MAX_KEY_ADJUST - 1.0).abs() < 1e-5);
    }

    #[test]
    fn the_eq_knob_inverts_the_eq_law() {
        for knob in [0.1, 0.3, 0.5, 0.7, 1.0] {
            assert!((eq_knob(db_of_eq(knob)) - knob).abs() < 1e-4, "{knob}");
        }
    }

    #[test]
    fn an_external_mixer_resets_and_locks_the_controls_it_takes_over() {
        let mut m = MixerView::new();
        let mut out = Vec::new();
        m.apply(Action::Volume { channel: 0 }, Trigger::Set(0.2), &mut out);
        m.apply(Action::Crossfader, Trigger::Set(0.1), &mut out);
        m.apply(Action::MasterVolume, Trigger::Set(0.3), &mut out);
        out.clear();
        let lock = MixerLock {
            channel: true,
            eq_gain: true,
            master: true,
            fx: false,
        };
        m.set_lock(lock, &mut out);
        assert!((m.channels[0].fader - 1.0).abs() < f32::EPSILON);
        assert!((m.crossfader - 0.5).abs() < f32::EPSILON);
        assert!((m.master - 0.3).abs() < f32::EPSILON);
        assert!(!out.is_empty());
        out.clear();
        for action in [
            Action::Volume { channel: 0 },
            Action::Eq {
                channel: 0,
                band: 0,
            },
            Action::Gain { channel: 0 },
            Action::MasterVolume,
            Action::Crossfader,
        ] {
            assert!(m.apply(action, Trigger::Set(0.0), &mut out));
        }
        assert!(out.is_empty(), "{out:?}");
        m.apply(Action::Filter { channel: 0 }, Trigger::Set(0.9), &mut out);
        assert!(!out.is_empty());
    }

    #[test]
    fn channel_meters_show_minus_3_db_and_the_headroom_when_asked() {
        assert!((channel_meter_gain(-3.0, false) - 0.707_95).abs() < 1e-5);
        assert!((channel_meter_gain(-3.0, true) - 0.501_2).abs() < 1e-3);
        assert!((channel_meter_gain(0.0, true) - 0.707_95).abs() < 1e-5);
    }

    #[test]
    fn a_hardware_main_is_shown_and_the_software_master_stays_at_full() {
        let mut m = MixerView::new();
        let mut out = Vec::new();
        m.apply(Action::MasterVolume, Trigger::Set(0.6), &mut out);
        m.set_hardware_main(true, &mut out);
        assert_eq!(mixer(&out).last(), Some(&MixerCommand::MasterVolume(1.0)));
        out.clear();
        m.apply(Action::HardwareMasterVolume, Trigger::Set(0.3), &mut out);
        m.apply(Action::MasterVolume, Trigger::Set(0.5), &mut out);
        assert!(out.is_empty(), "nothing reaches the engine: {out:?}");
        assert!((m.hardware_main.level - 0.3).abs() < 1e-6);
        assert!(m.all_commands().iter().any(|c| matches!(
            c,
            Command::Mixer(MixerCommand::MasterVolume(v)) if (*v - 1.0).abs() < 1e-6
        )));
        m.set_hardware_main(true, &mut out);
        assert!(out.is_empty(), "no repeat while it stays on");
        m.set_hardware_main(false, &mut out);
        assert_eq!(
            mixer(&out),
            [MixerCommand::MasterVolume(0.5)],
            "the saved level is back"
        );
        assert!((m.status().master_volume - 0.5).abs() < 1e-6);
        out.clear();
        m.apply(Action::HardwareMasterVolume, Trigger::Set(0.7), &mut out);
        assert_eq!(
            mixer(&out),
            [MixerCommand::MasterVolume(0.7)],
            "through another card the knob is the software master"
        );
    }

    fn mixer(out: &[Command]) -> Vec<MixerCommand> {
        out.iter()
            .filter_map(|c| match c {
                Command::Mixer(m) => Some(*m),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn knobs_for_out_mappings_are_where_the_controls_set_them() {
        let mut m = MixerView::new();
        let mut out = Vec::new();
        m.apply(Action::Volume { channel: 2 }, Trigger::Set(0.4), &mut out);
        m.apply(Action::Filter { channel: 1 }, Trigger::Set(0.8), &mut out);
        m.apply(Action::Crossfader, Trigger::Set(0.1), &mut out);
        let k = m.knobs();
        assert!((k.fader[2] - 0.4).abs() < 1e-6 && (k.crossfader - 0.1).abs() < 1e-6);
        assert!((k.filter[1] - 0.8).abs() < 1e-6 && (k.filter[0] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn faders_and_knobs_set_and_step() {
        let mut m = MixerView::new();
        let mut out = Vec::new();
        assert!(m.apply(Action::Volume { channel: 1 }, Trigger::Set(0.25), &mut out));
        assert!(m.apply(
            Action::Volume { channel: 1 },
            Trigger::Delta(16.0),
            &mut out
        ));
        assert_eq!(
            mixer(&out),
            [MixerCommand::Fader(1, 0.25), MixerCommand::Fader(1, 0.5)]
        );
        out.clear();
        m.apply(Action::Filter { channel: 0 }, Trigger::Set(1.0), &mut out);
        m.apply(Action::Gain { channel: 0 }, Trigger::Set(0.5), &mut out);
        assert_eq!(
            mixer(&out),
            [MixerCommand::Filter(0, 1.0), MixerCommand::Gain(0, 0.0)]
        );
    }

    #[test]
    fn gain_knob_follows_its_curve() {
        assert!(gain_db(0.5).abs() < 1e-5, "centre: 0 dB");
        assert!((gain_db(1.0) - 12.04).abs() < 0.01, "top: ×4");
        assert!((gain_db(0.25) + 12.04).abs() < 0.01, "a quarter: ÷4");
        assert_eq!(gain_db(0.0), f32::NEG_INFINITY, "bottom: silence");
        for db in [-12.0, 0.0, 6.0] {
            assert!((gain_db(gain_knob(db)) - db).abs() < 1e-4);
        }
    }

    #[test]
    fn mixer_fx_select_buttons() {
        let mut m = MixerView::new();
        let mut out = Vec::new();
        let select = |slot| Action::MixerFxSelect { slot };
        m.apply(select(2), Trigger::Press, &mut out);
        m.apply(select(2), Trigger::Release, &mut out);
        assert!(m.mixer_fx().iter().all(|&(fx, _)| fx == 2));
        m.apply(select(4), Trigger::Press, &mut out);
        m.apply(Action::MixerFxOn { channel: 1 }, Trigger::Press, &mut out);
        m.apply(Action::MixerFxOn { channel: 1 }, Trigger::Release, &mut out);
        m.apply(select(4), Trigger::Release, &mut out);
        assert_eq!(m.mixer_fx().map(|(fx, _)| fx), [2, 4, 2, 2]);
        let on = m.mixer_fx()[2].1;
        m.apply(Action::MixerFxOn { channel: 2 }, Trigger::Press, &mut out);
        m.apply(select(1), Trigger::Press, &mut out);
        m.apply(select(1), Trigger::Release, &mut out);
        m.apply(Action::MixerFxOn { channel: 2 }, Trigger::Release, &mut out);
        assert_eq!(m.mixer_fx().map(|(fx, _)| fx), [2, 4, 1, 2]);
        assert_eq!(m.mixer_fx()[2].1, on);
        assert!(m.mixer_fx()[1].1, "picking with it held: no switch");
        let on = m.mixer_fx()[0].1;
        m.apply(Action::MixerFxOn { channel: 0 }, Trigger::Press, &mut out);
        assert_eq!(m.mixer_fx()[0].1, on);
        m.apply(Action::MixerFxOn { channel: 0 }, Trigger::Release, &mut out);
        assert_eq!(m.mixer_fx()[0].1, !on);
        out.clear();
        m.apply(Action::Filter { channel: 1 }, Trigger::Set(1.0), &mut out);
        assert!(out.iter().any(|c| matches!(
            c,
            Command::Fx(FxCommand::MixerFxSelect(1, Some(MixerFx::TimeGater)))
        )));
        assert!(
            out.iter()
                .any(|c| matches!(c, Command::Mixer(MixerCommand::Filter(1, f)) if *f == 0.0))
        );
    }

    #[test]
    fn a_channel_fx_select_picks_for_its_channel_only() {
        let mut m = MixerView::new();
        let mut out = Vec::new();
        let pick = |channel, slot| Action::ChannelFxSelect { channel, slot };
        m.apply(pick(2, 3), Trigger::Press, &mut out);
        m.apply(pick(2, 3), Trigger::Release, &mut out);
        m.apply(pick(0, 1), Trigger::Press, &mut out);
        assert_eq!(m.mixer_fx().map(|(fx, _)| fx), [1, 0, 3, 0]);
        assert!(out.iter().any(|c| matches!(
            c,
            Command::Fx(FxCommand::MixerFxSelect(2, Some(MixerFx::Noise)))
        )));
        m.apply(pick(0, 0), Trigger::Press, &mut out);
        assert_eq!(m.mixer_fx()[0].0, 0, "0 is the plain filter");
    }

    #[test]
    fn the_next_mixer_fx_goes_round_to_the_filter() {
        let mut m = MixerView::new();
        let mut out = Vec::new();
        let mut shown = Vec::new();
        for _ in 0..6 {
            m.apply(Action::MixerFxNext, Trigger::Press, &mut out);
            m.apply(Action::MixerFxNext, Trigger::Release, &mut out);
            shown.push(m.mixer_fx()[3].0);
        }
        assert_eq!(shown, [1, 2, 3, 4, 0, 1]);
        assert!(m.mixer_fx().iter().all(|&(fx, _)| fx == 1), "every channel");
    }

    #[test]
    fn latched_switches_set_cue_and_filter() {
        let mut m = MixerView::new();
        let mut out = Vec::new();
        m.apply(
            Action::MonitorCue { channel: 1 },
            Trigger::Set(1.0),
            &mut out,
        );
        m.apply(
            Action::MonitorCue { channel: 1 },
            Trigger::Set(1.0),
            &mut out,
        );
        m.apply(
            Action::MonitorCue { channel: 1 },
            Trigger::Set(0.0),
            &mut out,
        );
        assert_eq!(
            mixer(&out),
            [
                MixerCommand::Cue(1, true),
                MixerCommand::Cue(1, true),
                MixerCommand::Cue(1, false)
            ]
        );
        m.apply(
            Action::MixerFxOn { channel: 2 },
            Trigger::Set(0.0),
            &mut out,
        );
        assert!(!m.channels[2].filter_on);
        m.apply(
            Action::MixerFxOn { channel: 2 },
            Trigger::Set(1.0),
            &mut out,
        );
        assert!(m.channels[2].filter_on);
        m.apply(
            Action::MixerFxOn { channel: 2 },
            Trigger::Set(1.0),
            &mut out,
        );
        assert!(m.channels[2].filter_on, "a switch sets, it does not toggle");
    }

    #[test]
    fn cue_toggles_and_presses_only() {
        let mut m = MixerView::new();
        let mut out = Vec::new();
        m.apply(Action::MonitorCue { channel: 2 }, Trigger::Press, &mut out);
        m.apply(
            Action::MonitorCue { channel: 2 },
            Trigger::Release,
            &mut out,
        );
        m.apply(Action::MonitorCue { channel: 2 }, Trigger::Press, &mut out);
        assert_eq!(
            mixer(&out),
            [MixerCommand::Cue(2, true), MixerCommand::Cue(2, false)]
        );
    }

    #[test]
    fn crossfader_switches() {
        let mut m = MixerView::new();
        let mut out = Vec::new();
        for v in [0.0, 0.5, 1.0] {
            m.apply(
                Action::XfaderAssign { channel: 3 },
                Trigger::Set(v),
                &mut out,
            );
            m.apply(Action::XfaderCurve, Trigger::Set(v), &mut out);
        }
        assert_eq!(
            mixer(&out),
            [
                MixerCommand::Assign(3, Assign::B),
                MixerCommand::CrossfaderCurve(1.0),
                MixerCommand::Assign(3, Assign::Thru),
                MixerCommand::CrossfaderCurve(0.0),
                MixerCommand::Assign(3, Assign::A),
                MixerCommand::CrossfaderCurve(0.5),
            ]
        );
    }

    #[test]
    fn eq_kill_toggles_and_follows_a_switch() {
        let mut m = MixerView::new();
        let mut out = Vec::new();
        let kill = Action::EqKill {
            channel: 0,
            band: 0,
        };
        assert!(m.apply(kill, Trigger::Press, &mut out));
        assert_eq!(mixer(&out), [MixerCommand::Eq(0, Band::Low, 0.0)]);
        assert!(m.knobs().kill[0][0]);
        out.clear();
        m.apply(kill, Trigger::Set(0.0), &mut out);
        assert_eq!(mixer(&out), [MixerCommand::Eq(0, Band::Low, 0.5)]);
        assert!(!m.knobs().kill[0][0]);
        out.clear();
        m.apply(kill, Trigger::Release, &mut out);
        assert!(out.is_empty());
        assert!(
            MixerLock {
                eq_gain: true,
                ..MixerLock::default()
            }
            .locks(kill)
        );
    }

    #[test]
    fn an_eq_reset_centres_the_bands_and_lifts_the_cuts_only() {
        let mut m = MixerView::new();
        let mut out = Vec::new();
        let eq = |band| Action::Eq { channel: 1, band };
        m.apply(eq(0), Trigger::Set(0.1), &mut out);
        m.apply(eq(2), Trigger::Set(0.9), &mut out);
        let kill = Action::EqKill {
            channel: 1,
            band: 1,
        };
        m.apply(kill, Trigger::Press, &mut out);
        m.apply(Action::Gain { channel: 1 }, Trigger::Set(0.8), &mut out);
        out.clear();
        m.reset_eq(1, &mut out);
        assert_eq!(
            mixer(&out),
            [
                MixerCommand::Eq(1, Band::Low, 0.5),
                MixerCommand::Eq(1, Band::Mid, 0.5),
                MixerCommand::Eq(1, Band::High, 0.5),
                MixerCommand::Eq(1, Band::MidLow, 0.5),
            ]
        );
        let knobs = m.knobs();
        assert_eq!(knobs.eq[1], [0.5; 4]);
        assert_eq!(knobs.kill[1], [false; 4]);
        assert!(
            (m.channels[1].gain - 0.8).abs() < f32::EPSILON,
            "gain stays"
        );

        m.apply(eq(0), Trigger::Set(0.2), &mut out);
        m.set_lock(
            MixerLock {
                eq_gain: true,
                ..MixerLock::default()
            },
            &mut out,
        );
        out.clear();
        m.reset_eq(1, &mut out);
        assert!(out.is_empty(), "a locked EQ stays");
    }

    #[test]
    fn other_actions_are_not_mixer_actions() {
        let mut out = Vec::new();
        assert!(!MixerView::new().apply(Action::PlayPause { deck: 0 }, Trigger::Press, &mut out));
        assert!(out.is_empty());
    }

    #[test]
    fn side_buttons_assign_and_release() {
        assert_eq!(side_assign(Assign::Thru, Assign::A, true), Assign::A);
        assert_eq!(side_assign(Assign::B, Assign::A, true), Assign::A);
        assert_eq!(side_assign(Assign::A, Assign::A, false), Assign::Thru);
        assert_eq!(side_assign(Assign::B, Assign::A, false), Assign::B);
    }

    #[test]
    fn all_commands_restore_every_control() {
        let mut m = MixerView::new();
        let mut out = Vec::new();
        m.apply(
            Action::Eq {
                channel: 1,
                band: 2,
            },
            Trigger::Set(0.0),
            &mut out,
        );
        let all = mixer(&m.all_commands());
        assert_eq!(all.len(), 4 * 11 + 8);
        assert!(all.contains(&MixerCommand::Eq(1, Band::High, 0.0)));
        assert!(all.contains(&MixerCommand::Assign(0, Assign::A)));
    }

    #[test]
    fn status_restores_the_controls() {
        let mut m = MixerView::new();
        let mut out = Vec::new();
        m.apply(Action::Gain { channel: 2 }, Trigger::Set(0.7), &mut out);
        m.apply(Action::Mute { channel: 1 }, Trigger::Press, &mut out);
        m.apply(Action::Balance { channel: 0 }, Trigger::Set(0.25), &mut out);
        m.color_parameter = 0.8;
        let status = m.status();
        let mut fresh = MixerView::new();
        fresh.restore(&status);
        assert_eq!(fresh.status(), status);
        assert!(
            fresh.all_commands().iter().any(|c| matches!(
                c,
                Command::Fx(FxCommand::MixerFxParameter(v)) if (*v - 0.8).abs() < 1e-6
            )),
            "the Color FX parameter goes to the engine"
        );
        assert!((status.gain[2] - 0.7).abs() < 1e-6);
        assert!((status.balance[0] + 0.5).abs() < 1e-6);
        assert_eq!(status.assign, [1, 2, 1, 2]);
    }

    #[test]
    fn status_keeps_faders_filters_crossfader_and_mute() {
        let mut m = MixerView::new();
        let mut out = Vec::new();
        m.apply(Action::Volume { channel: 3 }, Trigger::Set(0.4), &mut out);
        m.apply(Action::Filter { channel: 0 }, Trigger::Set(0.8), &mut out);
        m.apply(Action::Crossfader, Trigger::Set(0.9), &mut out);
        m.apply(Action::Mute { channel: 2 }, Trigger::Press, &mut out);
        let status = m.status();
        let mut fresh = MixerView::new();
        fresh.restore(&status);
        assert_eq!(fresh.status(), status);
        assert!((status.fader[3] - 0.4).abs() < 1e-6);
        assert!((status.filter[0] - 0.6).abs() < 1e-6);
        assert!((status.crossfader - 0.9).abs() < 1e-6);
        assert_eq!(status.mute, [false, false, true, false]);
        let old: MixerStatus = serde_json::from_str(r#"{"master_volume": 0.5}"#).unwrap();
        assert_eq!(old.fader, MixerStatus::default().fader);
    }
}
