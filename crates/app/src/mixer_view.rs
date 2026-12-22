use crate::toolkit::Space;
use crate::widgets::StyledMenu;
use eframe::egui::{self, Ui};
use fades_control::{Action, StemPart, Trigger};
use fades_engine::takeover::Key;
use fades_engine::{
    Assign, Band, ChannelState, Command, Dynamics, EngineState, FilterSetting, FxCommand,
    MAX_KEY_ADJUST, MIXER_FX_SLOTS, MixerCommand, MixerFx, MixerState, eq_gain, fader_gain,
    filter_setting,
};

use crate::i18n::tr;
use crate::mixer_layout::{
    self, COLUMN_SPACING, CUE_BUTTON, CUE_SPACE, Channel, FADER_GAP, Facts, Layout, Levels,
    MiniColumn, ROUTING_ROW, ROW_SPACING, RowMixer, STEM_SWITCH, STRIP_GAP, STRIP_SPACING, caption,
    column_width, diameter, knob_row,
};
use crate::theme;
use crate::toolkit::knob;
use crate::toolkit::{Button, Fader, Knob, Level, palette, value};
use crate::widgets::{self, meter};

mod direct;
mod input_menu;

pub use direct::{DirectCommand, DirectTarget};
pub use input_menu::read_peaks;
pub(crate) use input_menu::{Picked, input_label, input_picker, pair_picker};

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

pub(crate) const BANDS: [Band; 4] = [Band::Low, Band::Mid, Band::High, Band::MidLow];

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
    /// While a set plays: the controls the User took from it. A control
    /// the set plays shows the set's colour.
    pub(crate) set_plays: Option<std::sync::Arc<fades_engine::takeover::Mask>>,
    channels: [ChannelControls; 4],
    crossfader: f32,
    curve: f32,
    master: f32,
    hardware_main: HardwareMain,
    master_balance: f32,
    cue_mix: f32,
    cue_volume: f32,
    pub(crate) dynamics: Dynamics,
    pub(crate) compressor_amount: f32,
    pub fx_units: usize,
    pub four_band: bool,
    /// Where this frame drew each mini strip's columns: channel, column,
    /// left edge (tests).
    pub(crate) drawn_columns: Vec<(usize, MiniColumn, f32)>,
    /// The tint behind the strips.
    pub(crate) tint: crate::deck_tint::Tint,
    /// Where this frame drew each channel's FX routing row: its top
    /// (tests).
    pub(crate) drawn_routing: [Option<f32>; 4],
    /// Which channels play a live input.
    pub live: [bool; 4],
    /// Which channels have no key to shift: a live input, an Overbridge box.
    pub no_key: [bool; 4],
    /// How many inputs the audio device has.
    pub inputs: u16,
    /// Each device input's level this frame (linear peak), for the input
    /// meters.
    pub input_peaks: Vec<f32>,
    /// Each deck's stems, while its track has them.
    pub stems: [Option<[crate::screen::StemOverlay; 4]>; 4],
    /// Whether each deck's stems are there to work on
    /// (`DeckView::stems_usable`): their controls are greyed until then.
    pub stems_usable: [bool; 4],
    /// How far each stem's volume control is lit, as its meter.
    pub stem_meters: [[f32; fades_engine::STEMS]; 4],
    /// Where each channel sets its stem volumes.
    stem_levels: [StemLevels; 4],
    /// The strips show the EQ and the stem volumes together, always (the
    /// touch hub's Mixer page, where there is room): no STEM switch there.
    pub stem_place: mixer_layout::StemPlace,
    mixer_fx_slots: [MixerFx; 4],
    held_select: Option<(u8, bool)>,
    held_on: [Option<bool>; 4],
    fx_dirty: [bool; 4],
    /// The row gap of each single-column strip (`Layout::Single`), found
    /// frame by frame so that its rows fill the strip's height.
    single_gap: [f32; 4],
    /// The row gaps of each three-column strip's two columns (`Layout::Three`).
    three_gap: [[f32; 2]; 4],
    /// Room the hub's foot cards reach down past their controls (the home
    /// indicator's), 0 elsewhere.
    pub foot: f32,
    /// A phone's meter strip (in the inset opposite the island): where its
    /// left, compressor and right meters were drawn (empty elsewhere).
    pub master_meters: Vec<egui::Rect>,
    /// The whole meter strip, which is also the compressor threshold's
    /// touch area (`None` where there is none).
    pub master_strip: Option<egui::Rect>,
    /// The room a phone's master strip found under its COMP+LIM button last
    /// frame, which the meters take next (the button stands over the inset).
    pub master_slack: f32,
    /// Where each strip's slot began and ended in the last frame (deck, left,
    /// right): what the tabs over the mixer line up with.
    pub slots: Vec<(usize, f32, f32)>,
    /// How wide the cue and side buttons are, when not their usual size (the
    /// single-column strip's: as wide as its column).
    button_width: Option<f32>,
    color_parameter: f32,
    parameter_dirty: bool,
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

/// The channel meters read 3 dB under the channel's peak; the master
/// headroom is not shown on them (once the Headroom preference's default).
pub const CHANNEL_METER_GAIN: f32 = 0.707_95;

/// What a channel meter shows for the channel's peak `peak`.
/// How far the fader of a single-column strip runs below the column's foot.
const FADER_FOOT: f32 = 8.0;

/// How many gaps a single-column strip has between its groups of rows.
const ROWS_IN_SINGLE: f32 = 4.0;

pub fn channel_meter_level(peak: f32) -> f32 {
    peak * CHANNEL_METER_GAIN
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
            set_plays: None,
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
            tint: crate::deck_tint::Tint::Deck,
            drawn_routing: [None; 4],
            live: [false; 4],
            inputs: 0,
            input_peaks: Vec::new(),
            stems: Default::default(),
            no_key: [false; 4],
            stems_usable: [false; 4],
            stem_meters: Default::default(),
            stem_levels: [StemLevels::Deck; 4],
            stem_place: mixer_layout::StemPlace::Switch,
            mixer_fx_slots: MIXER_FX_SLOTS,
            held_select: None,
            held_on: [None; 4],
            fx_dirty: [false; 4],
            single_gap: [0.0; 4],
            three_gap: [[0.0; 2]; 4],
            foot: 0.0,
            slots: Vec::new(),
            master_meters: Vec::new(),
            master_strip: None,
            master_slack: 0.0,
            button_width: None,
            color_parameter: 0.5,
            parameter_dirty: false,
            lock: MixerLock::default(),
        }
    }

    /// An external mixer does the EQ, the filter and the limiter: none of
    /// them is drawn, nor the master meter.
    pub fn external(&self) -> bool {
        self.lock.channel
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

    /// The effect channel `i` has picked for its knob (`None`: the filter).
    fn effect_of(&self, i: usize) -> Option<MixerFx> {
        let c = &self.channels[i];
        (c.fx > 0).then(|| self.mixer_fx_slots[usize::from(c.fx - 1).min(3)])
    }

    fn fx_commands(&self, i: usize, out: &mut Vec<Command>) {
        let c = &self.channels[i];
        let commands = direct::filter_commands(i, c.filter, c.filter_on, self.effect_of(i));
        out.extend(commands.map(DirectCommand::command));
    }

    /// What a controller's value on `action` sends now, when only the
    /// value decides it (the direct path); `None` for any other control, a
    /// locked one, a cut EQ band, or MAIN while it sets the level in
    /// hardware.
    pub fn direct_target(&self, action: Action) -> Option<DirectTarget> {
        if self.lock.locks(action) {
            return None;
        }
        let channel = |c: usize| (c < 4).then_some(c);
        match action {
            Action::Volume { channel: c } => channel(c).map(DirectTarget::Fader),
            Action::Gain { channel: c } => channel(c).map(DirectTarget::Gain),
            Action::Eq { channel: c, band } if band < 4 => channel(c)
                .filter(|&c| !self.channels[c].kill[band])
                .map(|c| DirectTarget::Eq(c, band)),
            Action::Filter { channel: c } => {
                channel(c).map(|c| DirectTarget::Filter(c, self.effect_of(c)))
            }
            Action::Crossfader => Some(DirectTarget::Crossfader),
            Action::MasterVolume if !self.hardware_main.on => Some(DirectTarget::Master),
            Action::CueVolume => Some(DirectTarget::CueVolume),
            Action::CueMix => Some(DirectTarget::CueMix),
            Action::Balance { channel: c } => channel(c).map(DirectTarget::Balance),
            Action::MasterBalance => Some(DirectTarget::MasterBalance),
            _ => None,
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

    /// The channels whose strip is switched to STEM (knobs or faders in
    /// place of the EQ).
    pub fn stem_switch(&self) -> [bool; 4] {
        self.stem_levels.map(|l| l != StemLevels::Deck)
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
        let levels = match (
            stems && self.stem_place == mixer_layout::StemPlace::Switch,
            self.stem_levels[i],
        ) {
            (true, StemLevels::Knobs) => Levels::StemKnobs,
            (true, StemLevels::Faders) => Levels::StemFaders,
            _ => Levels::Eq,
        };
        Channel {
            param: c.fx > 0 && self.mixer_fx_slots[usize::from(c.fx - 1).min(3)].is_color(),
            levels,
        }
    }

    /// What every channel shares.
    pub fn facts(&self) -> Facts {
        Facts {
            fx_units: self.fx_units,
            four_band: self.four_band,
            stem_column: self.stem_place == mixer_layout::StemPlace::Beside,
            external: self.external(),
        }
    }

    /// One row's mixer, laid out as the plan says (`row`): the strips
    /// centred, the crossfader under them in the last row.
    /// The least height of the mixer's card in `row`.
    fn card_height(&self, ctx: &egui::Context, row: &RowMixer) -> f32 {
        if row.xf_card {
            // A phone's card runs down into the home indicator's room.
            let foot = if crate::phone::on(ctx) {
                self.foot
            } else {
                0.0
            };
            row.room + FADER_FOOT + foot
        } else if !row.crossfader {
            row.room
        } else {
            row.room + mixer_layout::CROSSFADER
        }
    }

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
        // Spare width goes round each strip, so the strips fill the card.
        let pad = if matches!(row.layout, Layout::Single | Layout::Three) {
            0.0
        } else {
            row.extra / (2.0 * channels.len().max(1) as f32)
        };
        // The card's background opens the mixer's layout panel.
        let background = egui::UiBuilder::new()
            .id_salt(("mixer card", channels))
            .sense(egui::Sense::click());
        let scope = ui.scope_builder(background, |ui| {
            let card = if row.xf_card {
                // Close to its foot, so the faders can run low.
                theme::card(&theme::get(ui.ctx())).inner_margin(egui::Margin {
                    bottom: 2,
                    ..egui::Margin::same(10)
                })
            } else {
                theme::card(&theme::get(ui.ctx()))
            };
            card.show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.set_min_height(self.card_height(ui.ctx(), row));
                ui.spacing_mut().item_spacing.y = ROW_SPACING;
                // The deck tint: each strip's wash is painted over the whole
                // card, once it is known, so the mixer reads as one block
                // with its deck.
                let wash = ui.painter().add(egui::Shape::Noop);
                let mut spans: Vec<(usize, f32, f32)> = Vec::new();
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
                            let from = ui.cursor().left();
                            ui.add_space(pad);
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
                            ui.add_space(pad);
                            spans.push((i, from, ui.min_rect().right().max(from)));
                        }
                        (left, ui.cursor().left())
                    })
                    .inner;
                let top = ui.min_rect().top();
                let strips = egui::Rect::from_x_y_ranges(strips.0..=strips.1, top..=top + tall);
                if row.crossfader && !row.xf_card {
                    self.crossfader_row(ui, &mut send);
                }
                (strips, wash, spans)
            })
        });
        crate::widgets::panel_menu(&scope.response, |ui| (menu.layout)(ui));
        if row.crossfader && row.xf_card {
            // The crossfader has a panel of its own under the strips.
            ui.add_space(mixer_layout::CROSSFADER_GAP);
            theme::card(&theme::get(ui.ctx())).show(ui, |ui| {
                ui.set_width(ui.available_width());
                self.crossfader_row(ui, &mut send);
                ui.add_space(self.foot);
            });
        }
        let card = scope.inner;
        let (strips, wash, spans) = card.inner;
        self.slots = slot_edges(&spans, card.response.rect);
        paint_washes(ui, (wash, self.tint), &self.slots, card.response.rect);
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
            strips,
        }
    }

    fn crossfader_row(&mut self, ui: &mut Ui, send: &mut impl FnMut(MixerCommand)) {
        {
            let strips = ui.min_rect().width();
            ui.add_space(Space::XS);
            ui.horizontal(|ui| {
                let played = set_plays(self.set_plays.as_deref(), Key::Crossfader);
                let mut fader = Fader::new(&mut self.crossfader, 0.0..=1.0, 0.5, strips - 8.0)
                    .readout(|v| format!("< {:.0} · {:.0} >", (1.0 - v) * 100.0, v * 100.0))
                    .horizontal()
                    .no_ticks();
                if played {
                    fader = fader.lit(crate::theme::get(ui.ctx()).mix);
                }
                let xf = ui.add_enabled(!self.lock.channel, fader);
                crate::learn_mode::tag(ui, xf.rect, Action::Crossfader);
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
    /// the knob is centred with the buttons around it); `diameter`: the
    /// knob's dial (as tall as the bar's buttons there).
    pub fn main_volume(
        &mut self,
        ui: &mut Ui,
        (caption, diameter): (knob::Caption, f32),
        out: &mut Vec<Command>,
    ) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            if self.hardware_main.on {
                let mut shown = self.hardware_main.level;
                ui.add_enabled_ui(false, |ui| {
                    ui.add(
                        Knob::new(&mut shown, 0.0..=1.0, 0.8, "MAIN")
                            .arc(palette().text_dim)
                            .diameter(diameter)
                            .caption(caption),
                    );
                })
                .response
                .on_disabled_hover_text(tr("Set by the MAIN knob on the controller"));
                return;
            }
            let knob = ui
                .add_enabled_ui(!self.lock.master, |ui| {
                    ui.add(
                        Knob::new(&mut self.master, 0.0..=1.0, 0.8, "MAIN")
                            .arc(palette().text_dim)
                            .diameter(diameter)
                            .caption(caption),
                    )
                })
                .inner;
            crate::learn_mode::tag(ui, knob.rect, Action::MasterVolume);
            let moved = knob.changed();
            if moved {
                out.push(Command::Mixer(MixerCommand::MasterVolume(self.master)));
            }
        });
    }

    /// The main volume as a vertical fader `length` long (the touch layout's
    /// master section, beside its vertical level meter).
    pub fn main_fader(&mut self, ui: &mut Ui, length: f32, out: &mut Vec<Command>) {
        if self.hardware_main.on {
            let mut shown = self.hardware_main.level;
            ui.add_enabled(
                false,
                Fader::new(&mut shown, 0.0..=1.0, 0.8, length).no_ticks(),
            )
            .on_disabled_hover_text(tr("Set by the MAIN knob on the controller"));
            return;
        }
        let fader = ui.add_enabled(
            !self.lock.master,
            Fader::new(&mut self.master, 0.0..=1.0, 0.8, length).no_ticks(),
        );
        crate::learn_mode::tag(ui, fader.rect, Action::MasterVolume);
        if fader.changed() {
            out.push(Command::Mixer(MixerCommand::MasterVolume(self.master)));
        }
    }

    /// The master's dynamics button: a click for the next of off, limiter,
    /// compressor + limiter. `height`: as tall as the buttons beside it.
    pub fn dynamics(
        &mut self,
        ui: &mut Ui,
        state: &MixerState,
        height: f32,
        out: &mut Vec<Command>,
    ) {
        self.dynamics_sized(ui, state, (DYNAMICS_WIDTH, height), out);
    }

    /// The dynamics button at a size of its own.
    pub fn dynamics_sized(
        &mut self,
        ui: &mut Ui,
        state: &MixerState,
        (width, height): (f32, f32),
        out: &mut Vec<Command>,
    ) {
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
                    .size(egui::vec2(width, height)),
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

    /// The master's dynamics standing up beside its level meter: the gain
    /// reduction hangs from the top (the meter upside down: orange for the
    /// compressor, red after it for the limiter, up to 12 dB), and a white
    /// mark for the compressor threshold (at the top nothing is compressed),
    /// dragged down (stronger) or up
    /// while the compressor is on; double-click for the default.
    pub fn dynamics_column(
        &mut self,
        ui: &mut Ui,
        state: &MixerState,
        (width, length): (f32, f32),
        out: &mut Vec<Command>,
    ) {
        let (bar, mut response) =
            ui.allocate_exact_size(egui::vec2(width, length), egui::Sense::click_and_drag());
        let p = palette();
        let compresses = self.dynamics.compresses();
        if compresses {
            // The mark is a level: at the top (0 dB) nothing is compressed,
            // the lower it stands the stronger the compressor.
            let mut threshold = threshold_of(self.compressor_amount);
            crate::toolkit::drag::interact(
                ui,
                &mut response,
                &mut threshold,
                &(0.0..=1.0),
                threshold_of(fades_engine::BUS_DEFAULT_AMOUNT),
                (bar.height(), crate::toolkit::drag::Axis::Vertical),
            );
            if response.changed() {
                self.compressor_amount = threshold_of(threshold);
                out.push(Command::Mixer(MixerCommand::CompressorAmount(
                    self.compressor_amount,
                )));
            }
        }
        response.on_hover_text(tr(
            "Gain reduction; drag the mark: compressor threshold, down is stronger (double-click: default)",
        ));
        paint_reduction(ui, bar, state);
        if compresses {
            let y = bar.top() + bar.height() * mark_from_top(self.compressor_amount);
            ui.painter().line_segment(
                [egui::pos2(bar.left(), y), egui::pos2(bar.right(), y)],
                egui::Stroke::new(2.0, p.text),
            );
        }
    }

    /// A phone's meter strip, `rect` tall and wide as the inset it stands in:
    /// the left level, the compressor's gain reduction and the right level
    /// side by side, with the compressor threshold a mark across all three,
    /// dragged (the whole strip is the touch area) while the compressor is on.
    pub fn meter_strip(
        &mut self,
        ui: &mut Ui,
        state: &MixerState,
        rect: egui::Rect,
        out: &mut Vec<Command>,
    ) {
        let mut response = ui.interact(
            rect,
            ui.scope_id().with("meter strip"),
            egui::Sense::click_and_drag(),
        );
        let compresses = self.dynamics.compresses();
        if compresses {
            // The mark is a level on the meters: the stronger the compressor,
            // the lower it stands, and it follows the finger.
            let mut threshold = threshold_of(self.compressor_amount);
            crate::toolkit::drag::interact(
                ui,
                &mut response,
                &mut threshold,
                &(0.0..=1.0),
                threshold_of(fades_engine::BUS_DEFAULT_AMOUNT),
                (rect.height(), crate::toolkit::drag::Axis::Vertical),
            );
            if response.changed() {
                self.compressor_amount = threshold_of(threshold);
                out.push(Command::Mixer(MixerCommand::CompressorAmount(
                    self.compressor_amount,
                )));
            }
        }
        let width = STRIP_METER;
        let room = (rect.width() - 3.0 * width) / 4.0;
        let column = |i: usize| {
            let left = rect.left() + room + (room + width) * i as f32;
            egui::Rect::from_x_y_ranges(left..=left + width, rect.y_range())
        };
        let peaks = &state.master_peak;
        let mut meters = Vec::with_capacity(3);
        for (i, level) in [0, 2, 1].into_iter().enumerate() {
            let at = column(i);
            if level == 2 {
                paint_reduction(ui, at, state);
            } else {
                let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(at));
                crate::widgets::meter_wide(&mut inner, &peaks[level..=level], rect.height(), width);
            }
            meters.push(at);
        }
        self.master_meters = meters;
        self.master_strip = Some(rect);
        if compresses {
            let y = rect.top() + rect.height() * mark_from_top(self.compressor_amount);
            ui.painter().line_segment(
                [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
                egui::Stroke::new(2.0, palette().text),
            );
        }
    }

    /// Channel `channel`'s EQ and filter to its stem volumes, or back (a
    /// controller's SHIFT + CUE).
    pub(crate) fn switch_stem_knobs(&mut self, channel: usize) {
        if let Some(levels) = self.stem_levels.get_mut(channel) {
            *levels = match levels {
                StemLevels::Deck => StemLevels::Knobs,
                StemLevels::Knobs | StemLevels::Faders => StemLevels::Deck,
            };
        }
    }

    /// Channel `channel` sets its stem volumes as knobs, or as faders
    /// (tests; on screen the STEM switch does it).
    #[cfg(test)]
    pub(crate) fn show_stem_levels(&mut self, channel: usize, faders: bool) {
        self.stem_levels[channel] = if faders {
            StemLevels::Faders
        } else {
            StemLevels::Knobs
        };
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

    /// Shows a move the mixer did not make itself (a set playing back).
    pub fn reflect(&mut self, command: &MixerCommand) {
        let channel = |c: usize| c < 4;
        match *command {
            MixerCommand::Gain(c, db) if channel(c) => self.channels[c].gain = gain_knob(db),
            MixerCommand::Eq(c, band, v) if channel(c) => {
                if let Some(n) = BANDS.iter().position(|b| *b == band) {
                    self.channels[c].eq[n] = v;
                    self.channels[c].kill[n] = false;
                }
            }
            MixerCommand::Fader(c, v) if channel(c) => self.channels[c].fader = v,
            MixerCommand::Cue(c, on) if channel(c) => self.channels[c].cue = on,
            MixerCommand::Assign(c, a) if channel(c) => self.channels[c].assign = a,
            MixerCommand::Balance(c, v) if channel(c) => self.channels[c].balance = v,
            MixerCommand::Mute(c, on) if channel(c) => self.channels[c].mute = on,
            MixerCommand::Crossfader(v) => self.crossfader = v,
            MixerCommand::CrossfaderCurve(v) => self.curve = v,
            MixerCommand::MasterBalance(v) => self.master_balance = v,
            MixerCommand::CueMix(v) => self.cue_mix = v,
            MixerCommand::CueVolume(v) => self.cue_volume = v,
            MixerCommand::CompressorAmount(v) => self.compressor_amount = v,
            MixerCommand::Dynamics(d) => self.dynamics = d,
            _ => {}
        }
    }

    /// Shows a channel effect's move the mixer did not make itself (a set
    /// playing back): the filter / mixer FX knob, its switch, the effect
    /// picked and the shared parameter. The plain filter's own command
    /// follows from these (`direct::filter_commands`).
    pub fn reflect_fx(&mut self, command: &FxCommand) {
        let channel = |c: usize| c < 4;
        match *command {
            FxCommand::MixerFxSelect(c, effect) if channel(c) => {
                let slot = effect.and_then(|e| self.mixer_fx_slots.iter().position(|s| *s == e));
                self.channels[c].fx = slot.map_or(0, |s| u8::try_from(s + 1).unwrap_or(0));
            }
            FxCommand::MixerFxOn(c, on) if channel(c) => self.channels[c].filter_on = on,
            FxCommand::MixerFxKnob(c, v) if channel(c) => self.channels[c].filter = v,
            FxCommand::MixerFxParameter(v) => self.color_parameter = v,
            _ => {}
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

    /// The crossfader's position, for the tests.
    #[cfg(test)]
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
        let level = [channel_meter_level(state.mixer.channel_peaks[i])];
        let compact = row.layout.compact();
        let side = row.side;
        // Under the EQ the fader takes all the room it leaves; beside the
        // EQ it runs the strip's height.
        let eq = mixer_layout::eq_height(row.layout, self.channel(i), self.facts());
        // Without an EQ the fader stands in its column.
        let gone = mixer_layout::eq_gone(self.channel(i), self.facts());
        let under = (!side || gone).then(|| row.fader_under(eq));
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x =
                if matches!(row.layout, Layout::Three | Layout::Single) {
                    mixer_layout::THREE_SPACING
                } else {
                    STRIP_SPACING
                };
            if row.layout == Layout::Single {
                self.single_column(ui, i, (row, tall), state, send, actions);
            } else if row.layout == Layout::Three {
                self.three_columns(ui, i, (row, tall), state, send, actions);
            } else if row.layout == Layout::Mini {
                // The right channel mirrors the left one; the meter sits
                // on the fader's inner side.
                let right = i % 2 == 1;
                for column in mixer_layout::mini_columns(right) {
                    if gone && column == MiniColumn::Eq {
                        continue;
                    }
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
                        MiniColumn::GainFx => {
                            self.column(ui, |this, ui| {
                                this.gain_and_effects(ui, i, true, state, send, actions);
                            });
                        }
                        MiniColumn::KeyCue => {
                            self.column(ui, |this, ui| {
                                this.key_and_cue(ui, i, true, state, send, actions);
                            });
                        }
                    }
                }
            } else if i % 2 == 1 {
                if side && !gone {
                    self.channel_fader(ui, i, row.fader, send);
                }
                self.levels_column(ui, i, (under, compact), send, actions);
                meter(ui, &level, tall);
                self.outer_column(ui, i, compact, state, send, actions);
            } else {
                self.outer_column(ui, i, compact, state, send, actions);
                meter(ui, &level, tall);
                self.levels_column(ui, i, (under, compact), send, actions);
                if side && !gone {
                    self.channel_fader(ui, i, row.fader, send);
                }
            }
        });
    }

    /// The strip of `Layout::Single`: the fader with its meter, and one column
    /// of everything else (it takes the strip's share of the spare width).
    fn single_column(
        &mut self,
        ui: &mut Ui,
        i: usize,
        (row, tall): (&RowMixer, f32),
        state: &EngineState,
        send: &mut impl FnMut(MixerCommand),
        actions: &mut Vec<(Action, Trigger)>,
    ) {
        let level = [channel_meter_level(state.mixer.channel_peaks[i])];
        // The spare width goes to the room round the fader, the meter and
        // the column: the same all the way across, borders included.
        let room = mixer_layout::THREE_SPACING + row.grow / 4.0;
        ui.spacing_mut().item_spacing.x = room;
        ui.add_space(Space::NONE);
        self.channel_fader(ui, i, tall + FADER_FOOT, send);
        meter(ui, &level, tall);
        // What the column does not need is spread evenly between its rows:
        // the gap is corrected each frame by what the column came short of.
        let gap = self.single_gap[i];
        let gone = mixer_layout::eq_gone(self.channel(i), self.facts());
        let external = self.external();
        self.button_width = Some(column_width(true));
        let used = self.column(ui, |this, ui| {
            ui.set_width(column_width(true));
            this.gain(ui, i, true, send);
            ui.add_space(gap);
            if !gone {
                this.levels_column(ui, i, (None, true), send, actions);
                ui.add_space(gap);
            }
            if !external {
                this.effect_knob(ui, i, true);
                ui.add_space(gap);
            }
            this.effect_rows(ui, (i, true, true), state, actions);
            ui.add_space(gap);
            this.key_and_cue(ui, i, true, state, send, actions);
        });
        self.button_width = None;
        ui.add_space(Space::NONE);
        let short = tall - used;
        if short.abs() > 1.0 {
            let gaps = ROWS_IN_SINGLE - f32::from(u8::from(gone)) - f32::from(u8::from(external));
            self.single_gap[i] = (gap + short / gaps).max(0.0);
            ui.ctx().request_repaint();
        }
    }

    /// The strip of `Layout::Three`: the fader with its meter, gain over
    /// the EQ, then the FX knob and routing over key, cue and crossfader side.
    fn three_columns(
        &mut self,
        ui: &mut Ui,
        i: usize,
        (row, tall): (&RowMixer, f32),
        state: &EngineState,
        send: &mut impl FnMut(MixerCommand),
        actions: &mut Vec<(Action, Trigger)>,
    ) {
        let level = [channel_meter_level(state.mixer.channel_peaks[i])];
        // The spare width goes to the room between the fader, the meter and
        // the columns and to their outer edges, the same all the way across.
        let beside = row.stems == mixer_layout::StemPlace::Beside;
        let spacing = if beside {
            mixer_layout::BESIDE_SPACING
        } else {
            mixer_layout::THREE_SPACING
        };
        let gone = mixer_layout::eq_gone(self.channel(i), self.facts());
        let external = self.external();
        let gaps = if beside { 5.0 } else { 4.0 } - f32::from(u8::from(gone));
        ui.spacing_mut().item_spacing.x = spacing + row.grow / gaps;
        ui.add_space(Space::NONE);
        self.channel_fader(ui, i, tall + FADER_FOOT, send);
        meter(ui, &level, tall);
        // What a column does not need is spread evenly between its groups of
        // rows: the gap is corrected each frame by what the column came short of.
        // Without an EQ the gain stands over the FX routing instead.
        let [first, second] = self.three_gap[i];
        let mut used = Vec::new();
        if !gone {
            let height = self.column(ui, |this, ui| {
                ui.set_width(column_width(true));
                this.gain(ui, i, true, send);
                ui.add_space(first);
                this.levels_column(ui, i, (None, true), send, actions);
            });
            used.push((0, height, 1.0_f32));
        }
        if beside {
            self.column(ui, |this, ui| this.stems_column(ui, i, actions));
        }
        let height = self.column(ui, |this, ui| {
            ui.set_width(column_width(true));
            if gone {
                this.gain(ui, i, true, send);
                ui.add_space(second);
            }
            if !external {
                this.effect_knob(ui, i, true);
                ui.add_space(second);
            }
            this.effect_rows(ui, (i, true, true), state, actions);
            ui.add_space(second);
            this.key_and_cue(ui, i, true, state, send, actions);
        });
        let gaps = 1.0 + f32::from(u8::from(gone)) + f32::from(u8::from(!external));
        used.push((1, height, gaps));
        ui.add_space(Space::NONE);
        for (slot, used, gaps) in used {
            let short = tall - used;
            if short.abs() > 1.0 {
                let gap = self.three_gap[i][slot];
                self.three_gap[i][slot] = (gap + short / gaps).max(0.0);
                ui.ctx().request_repaint();
            }
        }
    }

    /// The four stem volumes as a column of their own beside the EQ. A
    /// channel without stems, or whose stems are still to come, shows them
    /// greyed and still.
    fn stems_column(&mut self, ui: &mut Ui, i: usize, actions: &mut Vec<(Action, Trigger)>) {
        ui.set_width(column_width(true));
        let stems = self.stems[i].clone().unwrap_or_else(absent_stems);
        ui.add_enabled_ui(self.stems_usable[i], |ui| {
            stem_knobs(ui, i, true, (&stems, &self.stem_meters[i]), actions);
        });
    }

    /// A column of the strip, one knob wide.
    fn column(&mut self, ui: &mut Ui, add: impl FnOnce(&mut Self, &mut Ui)) -> f32 {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = COLUMN_SPACING;
            add(self, ui);
        })
        .response
        .rect
        .height()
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
        if !self.external() {
            self.effect_knob(ui, i, compact);
        }
        self.effect_rows(ui, (i, compact, false), state, actions);
    }

    /// The key, the cue and the crossfader side. A live input's strip has
    /// no key (its input is picked in the deck's panel): its cue comes
    /// right under the FX routing.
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
        if self.no_key[i] {
            // Its room stays, empty, so the buttons under it do not move.
            ui.scope(|ui| {
                ui.set_invisible();
                key_row(ui, i, compact, state, &mut Vec::new());
            });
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
            let levels = if self.stem_place == mixer_layout::StemPlace::Beside {
                StemLevels::Deck
            } else {
                self.stem_levels[i]
            };
            let stems = self.stems[i].clone().filter(|_| levels != StemLevels::Deck);
            let bands = if self.four_band { 4 } else { 3 };
            let gone = mixer_layout::eq_gone(self.channel(i), self.facts());
            match &stems {
                Some(s) => {
                    let stems = (s, &self.stem_meters[i]);
                    ui.add_enabled_ui(self.stems_usable[i], |ui| {
                        if levels == StemLevels::Faders {
                            stem_faders(ui, i, (compact, bands), stems, actions);
                        } else {
                            stem_knobs(ui, i, compact, stems, actions);
                        }
                    });
                }
                None if gone => {}
                None => self.eq(ui, i, compact, send),
            }
            if let Some(length) = fader {
                if !gone {
                    ui.add_space(FADER_GAP - COLUMN_SPACING);
                }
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
        let lit = if set_plays(self.set_plays.as_deref(), Key::Fader(i)) {
            crate::theme::get(ui.ctx()).mix
        } else {
            palette().lit
        };
        let c = &mut self.channels[i];
        let moved = ui
            .add_enabled_ui(!lock.channel, |ui| {
                let f = Fader::new(&mut c.fader, 0.0..=1.0, 1.0, length)
                    .readout(|v| value::gain(fader_gain(v)))
                    .lit(lit)
                    .no_ticks();
                let fader = ui.add(f);
                crate::learn_mode::tag(ui, fader.rect, Action::Volume { channel: i });
                fader.changed()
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
        let knob = ui.add(knob);
        crate::learn_mode::tag(ui, knob.rect, Action::Gain { channel: i });
        if knob.changed() {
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
            let (knob_moved, dot_clicked, knob) = ui
                .add_enabled_ui(!lock.eq_gain, |ui| {
                    knob_dot(
                        ui,
                        (compact, None),
                        (&mut c.eq[n], 0.0..=1.0, 0.5, label),
                        (c.kill[n], palette().danger, &hint, KILL),
                        Units {
                            readout: Some(|v| value::gain(eq_gain(v))),
                            step: Some(eq_step),
                        },
                    )
                })
                .inner;
            crate::learn_mode::tag(
                ui,
                knob,
                Action::Eq {
                    channel: i,
                    band: n,
                },
            );
            crate::learn_mode::tag(
                ui,
                dot_place(knob, compact),
                Action::EqKill {
                    channel: i,
                    band: n,
                },
            );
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
        let color = (self.channels[i].fx > 0)
            .then(|| self.mixer_fx_slots[usize::from(self.channels[i].fx - 1).min(3)])
            .filter(|fx| fx.is_color());
        let lock = self.lock;
        let c = &mut self.channels[i];
        let ((knob_moved, dot_clicked), picked, knob) = ui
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
        crate::learn_mode::tag(ui, knob, Action::Filter { channel: i });
        let dot = dot_place(knob, compact);
        crate::learn_mode::tag(ui, dot, Action::MixerFxOn { channel: i });
        if knob_moved {
            c.turn_filter(c.filter);
        }
        if dot_clicked {
            c.filter_on = !c.filter_on;
        }
        if let Some(fx) = picked {
            c.fx = fx;
        }
        if let Some(fx) = color {
            let knob = mixer_knob(&mut self.color_parameter, 0.0..=1.0, 0.5, "PARAM", compact)
                .arc(palette().sound);
            let moved = ui
                .add(knob)
                .on_hover_text(crate::fx_view::hints::color_parameter_hint(fx))
                .changed();
            self.parameter_dirty |= moved;
        }
        self.fx_dirty[i] |= knob_moved || dot_clicked || picked.is_some();
    }

    /// The switch for where the stem volumes are set (greyed until the track
    /// has stems to work on, but never in the way back to the EQ), and the
    /// FX unit routing.
    fn effect_rows(
        &mut self,
        ui: &mut Ui,
        (i, compact, stacked): (usize, bool, bool),
        state: &EngineState,
        actions: &mut Vec<(Action, Trigger)>,
    ) {
        let width = ui.available_width();
        if self.stem_place == mixer_layout::StemPlace::Beside {
            ui.allocate_space(egui::vec2(width, STEM_SWITCH));
        } else if self.stems[i].is_some()
            && (self.stems_usable[i] || self.stem_levels[i] != StemLevels::Deck)
        {
            let levels = self.stem_levels[i];
            let button = ui
                .add(
                    Button::new("STEM")
                        .lit(levels != StemLevels::Deck)
                        .text_size(9.5)
                        .size(egui::vec2(width, STEM_SWITCH)),
                )
                .on_hover_text(tr(levels.hint()));
            crate::learn_mode::tag(ui, button.rect, Action::StemKnobs { channel: i });
            if button.clicked() {
                self.stem_levels[i] = levels.next();
            }
            button.styled_menu(|ui| {
                for choice in StemLevels::ALL {
                    if crate::widgets::choice(ui, levels == choice, tr(choice.name())).clicked() {
                        self.stem_levels[i] = choice;
                        ui.close();
                    }
                }
            });
        } else {
            // Without stems the switch stays, greyed, so the strips line up
            // and the user sees why there is nothing to switch.
            let why = if self.stems[i].is_some() {
                "The stems are still being separated"
            } else {
                "This track has no stems"
            };
            let button = ui
                .add_enabled(
                    false,
                    Button::new("STEM")
                        .text_size(9.5)
                        .size(egui::vec2(width, STEM_SWITCH)),
                )
                .on_disabled_hover_text(tr(why));
            crate::learn_mode::tag(ui, button.rect, Action::StemKnobs { channel: i });
        }
        self.drawn_routing[i] = Some(ui.cursor().top());
        let assigned: Vec<bool> = (0..self.fx_units).map(|u| state.fx.assign[i][u]).collect();
        if stacked {
            ui.spacing_mut().item_spacing.y = COLUMN_SPACING;
            for (unit, &on) in assigned.iter().enumerate() {
                let button = ui
                    .add(
                        Button::new(["1", "2", "3", "4"][unit.min(3)])
                            .lit(on)
                            .size(egui::vec2(width, CUE_BUTTON)),
                    )
                    .on_hover_text(format!("{} {}", tr("Route through FX unit"), unit + 1));
                crate::learn_mode::tag(ui, button.rect, Action::FxAssign { channel: i, unit });
                if button.clicked() {
                    actions.push((Action::FxAssign { channel: i, unit }, Trigger::Press));
                }
            }
            return;
        }
        let row = egui::vec2(width, ROUTING_ROW);
        let centred = egui::Layout::left_to_right(egui::Align::Center);
        ui.allocate_ui_with_layout(row, centred, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            // Centred under the knobs.
            let knob = knob::width(diameter(compact));
            ui.add_space(((knob - widgets::TOGGLE_GRID_WIDTH) / 2.0).max(0.0));
            let (clicked, grid) =
                widgets::toggle_grid(ui, &assigned, palette().sound, "Route through FX unit");
            for unit in 0..assigned.len() {
                let cell = widgets::toggle_grid_cell(grid, unit);
                crate::learn_mode::tag(ui, cell, Action::FxAssign { channel: i, unit });
            }
            if let Some(unit) = clicked {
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
            let width = self
                .button_width
                .unwrap_or_else(|| CUE_WIDTH.min(ui.available_width()));
            let half = egui::vec2(width, CUE_BUTTON);
            let cue = ui
                .add(
                    Button::icon(crate::toolkit::button::Icon::Headphones)
                        .lit(c.cue)
                        .size(half),
                )
                .on_hover_text(tr("Headphone cue"));
            crate::learn_mode::tag(ui, cue.rect, Action::MonitorCue { channel: i });
            if cue.clicked() {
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
            crate::learn_mode::tag(ui, side.rect, Action::XfaderAssign { channel: i });
            let mut picked = side.clicked().then(|| next_side(c.assign));
            side.styled_menu(|ui| {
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

/// The slots the strips share across the card: neighbouring ones meet in
/// the middle of the gap, the first and the last reach the card's edges.
fn slot_edges(spans: &[(usize, f32, f32)], card: egui::Rect) -> Vec<(usize, f32, f32)> {
    let body = card.shrink(theme::BORDER);
    spans
        .iter()
        .enumerate()
        .map(|(n, &(i, from, to))| {
            let left = if n == 0 {
                body.left()
            } else {
                from - STRIP_GAP / 2.0
            };
            let right = spans
                .get(n + 1)
                .map_or(body.right(), |next| next.1 - STRIP_GAP / 2.0);
            (i, left, right.max(to.min(body.right())))
        })
        .collect()
}

/// The deck tints behind the strips, one per slot, over the card's body.
fn paint_washes(
    ui: &Ui,
    (wash, tint): (egui::layers::ShapeIdx, crate::deck_tint::Tint),
    slots: &[(usize, f32, f32)],
    card: egui::Rect,
) {
    let t = theme::get(ui.ctx());
    let y = card.shrink(theme::BORDER).y_range();
    let shapes = slots
        .iter()
        .map(|&(i, left, right)| {
            let rect = egui::Rect::from_x_y_ranges(left..=right, y);
            tint.shape(&t, i, rect)
        })
        .collect();
    ui.painter().set(wash, egui::Shape::Vec(shapes));
}

/// The share of the dynamics bar lit for a gain change in dB (negative
/// when the sound is turned down): full at 12 dB of reduction.
pub(crate) fn reduction_share(db: f32) -> f32 {
    (-db / 12.0).clamp(0.0, 1.0)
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
const CUE_WIDTH: f32 = if cfg!(target_os = "ios") { 46.0 } else { 30.0 };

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
    let (moved, clicked, knob) = knob_dot(
        ui,
        (compact, Some((palette().lit, None))),
        (&mut key, -1.0..=1.0, 0.0, "KEY"),
        (keylock, palette().lit, "Keylock", "ON"),
        Units {
            readout: Some(|v| format!("{:+.1} st", v * MAX_KEY_ADJUST)),
            step: Some(key_step),
        },
    );
    crate::learn_mode::tag(ui, knob, Action::KeyAdjust { deck: i });
    crate::learn_mode::tag(ui, dot_place(knob, compact), Action::Keylock { deck: i });
    if moved {
        let set = Trigger::Set(f32::midpoint(key, 1.0));
        actions.push((Action::KeyAdjust { deck: i }, set));
    }
    if clicked {
        actions.push((Action::Keylock { deck: i }, Trigger::Press));
    }
}

/// The stems of a track that has none: their names, greyed, at full volume.
fn absent_stems() -> [crate::screen::StemOverlay; 4] {
    let dim = palette().text_dim;
    let names = fades_encode::generated_stems();
    std::array::from_fn(|stem| crate::screen::StemOverlay {
        name: crate::deck_view::stem_name(&names, stem),
        colour: dim,
        volume: 1.0,
        muted: false,
        filter: 0.5,
        filter_on: false,
    })
}

/// The four stem volumes in place of the EQ; the dot beside each mutes
/// its stem.
fn stem_knobs(
    ui: &mut Ui,
    deck: usize,
    compact: bool,
    (stems, meters): (&[crate::screen::StemOverlay; 4], &[f32; 4]),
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
        let (moved, muted, knob) = knob_dot(
            ui,
            (compact, Some((colour, Some(meters[stem])))),
            (&mut volume, 0.0..=1.0, 1.0, &name),
            (s.muted, s.colour, &hint, KILL),
            Units {
                readout: None,
                step: None,
            },
        );
        let part = |part| Action::Stem { deck, stem, part };
        crate::learn_mode::tag(ui, knob, part(StemPart::Volume));
        crate::learn_mode::tag(ui, dot_place(knob, compact), part(StemPart::Mute));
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
    (stems, meters): (&[crate::screen::StemOverlay; 4], &[f32; 4]),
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
                let level = Level::new(&mut volume, 1.0, colour, egui::vec2(width, height))
                    .meter(Some(meters[stem]));
                let fader = ui.add(level).on_hover_text(&s.name);
                crate::learn_mode::tag(ui, fader.rect, part(StemPart::Volume));
                if fader.changed() {
                    actions.push((part(StemPart::Volume), Trigger::Set(volume)));
                }
                let letter: String = s.name.chars().take(1).collect::<String>().to_uppercase();
                let button = ui
                    .add(
                        Button::new(&letter)
                            .lit(!s.muted)
                            .color(s.colour)
                            .text_size(9.5)
                            .size(egui::vec2(width, mute)),
                    )
                    .on_hover_text(format!("{} {}", tr("Mute"), s.name));
                crate::learn_mode::tag(ui, button.rect, part(StemPart::Mute));
                if button.clicked() {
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
) -> ((bool, bool), Option<u8>, egui::Rect) {
    let filter = fx == 0;
    let colour = palette().sound;
    let (moved, dot, knob) = knob_dot(
        ui,
        (compact, Some((colour, None))),
        (value, -1.0..=1.0, 0.0, label),
        (on, colour, "Filter / mixer FX on / off", "ON"),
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
    // A finger is wider than the name.
    let touch = if cfg!(target_os = "ios") { 8.0 } else { 0.0 };
    let pick = ui
        .interact(
            name.expand(touch),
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
    ((moved, dot), picked, knob)
}

/// Whether a set plays `key` now (it plays, and the User did not take it).
fn set_plays(mask: Option<&fades_engine::takeover::Mask>, key: Key) -> bool {
    mask.is_some_and(|m| !m.taken(key))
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

/// The touch pill's word for a switch that silences (an EQ band, a stem).
const KILL: &str = "KILL";

/// A knob with a small switch beside it, level with the knob's centre;
/// on touch screens the switch is a pill showing `text`. The knob's arc
/// comes with its colour and, as a meter, how much of it is lit.
fn knob_dot(
    ui: &mut Ui,
    (compact, arc): (bool, Option<(eframe::egui::Color32, Option<f32>)>),
    (value, range, default, label): (&mut f32, std::ops::RangeInclusive<f32>, f32, &str),
    (on, color, hint, text): (bool, eframe::egui::Color32, &str, &str),
    units: Units,
) -> (bool, bool, egui::Rect) {
    let mut knob = mixer_knob(value, range, default, label, compact);
    if let Some(step) = units.step {
        knob = knob.steps(step);
    }
    if let Some(readout) = units.readout {
        knob = knob.readout(readout);
    }
    if let Some((arc, meter)) = arc {
        knob = knob.arc(arc).meter(meter);
    }
    let knob = ui.add(knob);
    if mixer_layout::KILL_ROW > 0.0 {
        // Touch: the switch is a pill on its own line.
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(knob.rect.width(), mixer_layout::KILL_ROW),
            egui::Sense::hover(),
        );
        let pill = widgets::pad(
            &mut ui.new_child(egui::UiBuilder::new().max_rect(rect)),
            text,
            on.then_some(color),
            rect.size(),
        )
        .on_hover_text(tr(hint));
        return (knob.changed(), pill.clicked(), knob.rect);
    }
    let dot = widgets::dot_at(ui, dot_place(knob.rect, compact), on, color, hint).clicked();
    (knob.changed(), dot, knob.rect)
}

/// Where the lamp of a mixer knob drawn at `knob` sits: on the name's
/// line, at the ring's left edge (the right side stays free for the arrow
/// after a name that opens a list).
fn dot_place(knob: egui::Rect, compact: bool) -> egui::Rect {
    if mixer_layout::KILL_ROW > 0.0 {
        return egui::Rect::from_min_size(
            knob.left_bottom() + egui::vec2(0.0, COLUMN_SPACING),
            egui::vec2(knob.width(), mixer_layout::KILL_ROW),
        );
    }
    let ring_left = knob.center().x - diameter(compact) / 2.0;
    let line = knob.bottom() - caption(compact).size().1 / 2.0;
    egui::Rect::from_center_size(
        egui::pos2(ring_left - DOT_CLEAR, line),
        egui::Vec2::splat(widgets::DOT),
    )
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

    /// Channel `channel`'s filter / FX knob back to its centre (the
    /// effect, if one is picked, stays); a locked FX section stays too.
    pub fn reset_filter(&mut self, channel: usize, out: &mut Vec<Command>) {
        if self.lock.fx || channel >= self.channels.len() {
            return;
        }
        self.channels[channel].turn_filter(ChannelControls::default().filter);
        self.fx_commands(channel, out);
    }

    /// Channel `channel`'s strip shows its stem volumes as knobs.
    pub fn stem_knobs(&self, channel: usize) -> bool {
        self.stem_levels.get(channel) == Some(&StemLevels::Knobs)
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
        if self.apply_direct(action, trigger, out) {
            return true;
        }
        let mut send = |c: MixerCommand| out.push(Command::Mixer(c));
        match action {
            Action::Eq { channel, band } if channel < 4 && band < 4 => {
                // A cut band (a band not cut goes through `apply_direct`).
                if let Some(v) = level(self.channels[channel].eq[band], trigger) {
                    self.channels[channel].eq[band] = v;
                    let sent = self.channels[channel].eq_sent(band);
                    let band = BANDS[band];
                    send(MixerCommand::Eq(channel, band, sent));
                }
            }
            Action::MonitorCue { channel } if channel < 4 => {
                if let Some(on) = latch(self.channels[channel].cue, trigger) {
                    self.channels[channel].cue = on;
                    send(MixerCommand::Cue(channel, on));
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
            _ => return false,
        }
        true
    }

    /// A control whose commands follow from its value alone: sent by the
    /// rule the controllers' direct path shares (`DirectTarget`).
    fn apply_direct(&mut self, action: Action, trigger: Trigger, out: &mut Vec<Command>) -> bool {
        let Some(target) = self.direct_target(action) else {
            return false;
        };
        let Some(v) = level(self.direct_value(target), trigger) else {
            return true;
        };
        match target {
            DirectTarget::Fader(c) => self.channels[c].fader = v,
            DirectTarget::Gain(c) => self.channels[c].gain = v,
            DirectTarget::Eq(c, band) => self.channels[c].eq[band] = v,
            DirectTarget::Filter(c, _) => self.channels[c].turn_filter(v * 2.0 - 1.0),
            DirectTarget::Crossfader => self.crossfader = v,
            DirectTarget::Master => self.master = v,
            DirectTarget::CueVolume => self.cue_volume = v,
            DirectTarget::CueMix => self.cue_mix = v,
            DirectTarget::Balance(c) => self.channels[c].balance = v * 2.0 - 1.0,
            DirectTarget::MasterBalance => self.master_balance = v * 2.0 - 1.0,
        }
        out.extend(target.commands(v).into_iter().map(DirectCommand::command));
        true
    }

    /// Where `target`'s control stands, 0 to 1.
    fn direct_value(&self, target: DirectTarget) -> f32 {
        match target {
            DirectTarget::Fader(c) => self.channels[c].fader,
            DirectTarget::Gain(c) => self.channels[c].gain,
            DirectTarget::Eq(c, band) => self.channels[c].eq[band],
            DirectTarget::Filter(c, _) => f32::midpoint(self.channels[c].filter, 1.0),
            DirectTarget::Crossfader => self.crossfader,
            DirectTarget::Master => self.master,
            DirectTarget::CueVolume => self.cue_volume,
            DirectTarget::CueMix => self.cue_mix,
            DirectTarget::Balance(c) => f32::midpoint(self.channels[c].balance, 1.0),
            DirectTarget::MasterBalance => f32::midpoint(self.master_balance, 1.0),
        }
    }
}

/// The width of one meter of a phone's meter strip.
const STRIP_METER: f32 = 12.0;

/// The gain reduction hanging from the top of `bar`'s middle (the meter
/// upside down): orange for the compressor, red after it for the limiter,
/// up to 12 dB.
fn paint_reduction(ui: &Ui, bar: egui::Rect, state: &MixerState) {
    let p = palette();
    let compressor = reduction_share(state.compressor_db);
    let total = reduction_share(state.compressor_db + state.limiter_db);
    let part = |from: f32, to: f32| {
        egui::Rect::from_min_max(
            egui::pos2(bar.center().x - 4.0, bar.top() + bar.height() * from),
            egui::pos2(bar.center().x + 4.0, bar.top() + bar.height() * to),
        )
    };
    ui.painter()
        .rect_filled(part(0.0, compressor), 1.0, p.sound);
    ui.painter()
        .rect_filled(part(compressor, total), 1.0, p.danger);
}

/// Where the compressor's threshold mark sits on the gain reduction line
/// (0 = left, 1 = right) for `amount` (0 = light, 1 = strong); the same
/// rule turns a mark position back into an amount.
fn threshold_of(amount: f32) -> f32 {
    1.0 - amount
}

/// Where the threshold mark stands on a vertical meter, from its top (0) to
/// its bottom (1): the top is 0 dB, where nothing is compressed, and the
/// stronger the compressor the lower the mark. The same rule as
/// [`threshold_of`] with top for right.
fn mark_from_top(amount: f32) -> f32 {
    1.0 - threshold_of(amount.clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_threshold_mark_compresses_nothing_at_the_top_or_right() {
        // No compression: top of a vertical meter, right of a horizontal one.
        assert!(mark_from_top(0.0).abs() < 1e-6);
        assert!((threshold_of(0.0) - 1.0).abs() < 1e-6);
        // Stronger: lower, and further left.
        assert!(mark_from_top(0.9) > mark_from_top(0.1));
        assert!(threshold_of(0.9) < threshold_of(0.1));
    }

    #[test]
    fn a_knob_lamp_sits_left_of_the_ring_on_the_name_line() {
        for compact in [false, true] {
            let knob = egui::Rect::from_min_size(egui::pos2(100.0, 50.0), egui::vec2(48.0, 60.0));
            let dot = dot_place(knob, compact);
            let ring_left = knob.center().x - diameter(compact) / 2.0;
            assert!((dot.center().x - (ring_left - DOT_CLEAR)).abs() < 1e-3);
            assert!(dot.center().y < knob.bottom() && dot.center().y > knob.center().y);
            assert_eq!(dot.size(), egui::Vec2::splat(widgets::DOT));
        }
    }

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
    fn an_external_mixer_takes_the_eq_and_the_filter_off_the_strips() {
        use crate::mixer_layout::{eq_gone, eq_height, gain_fx_height};
        let mut m = MixerView::new();
        let (shape, internal) = (m.channel(0), m.facts());
        m.set_lock(
            MixerLock {
                channel: true,
                ..MixerLock::default()
            },
            &mut Vec::new(),
        );
        let external = m.facts();
        assert!(!eq_gone(shape, internal) && eq_gone(shape, external));
        assert!(eq_height(Layout::Full, shape, internal) > 0.0);
        assert!(eq_height(Layout::Full, shape, external).abs() < f32::EPSILON);
        assert!(
            gain_fx_height(Layout::Full, shape, external)
                < gain_fx_height(Layout::Full, shape, internal)
        );
    }

    #[test]
    fn channel_meters_show_minus_3_db_without_the_headroom() {
        assert_eq!(CHANNEL_METER_GAIN.to_bits(), 0.707_95f32.to_bits());
        for peak in [0.0f32, 0.25, 1.0, 1.7] {
            assert_eq!(
                channel_meter_level(peak).to_bits(),
                (peak * 0.707_95).to_bits(),
                "as the meters read at the default settings"
            );
        }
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
    fn a_filter_reset_centres_the_knob_and_switches_it_off() {
        let mut m = MixerView::new();
        let mut out = Vec::new();
        m.apply(Action::Filter { channel: 1 }, Trigger::Set(0.9), &mut out);
        assert!(m.knobs().filter[1] > 0.6);
        out.clear();
        m.reset_filter(1, &mut out);
        assert!((m.knobs().filter[1] - 0.5).abs() < 1e-6);
        assert!(!out.is_empty(), "the engine hears it");
        assert!(!m.channels[1].filter_on);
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

    /// The channel effects' commands: the mixer that sent them and a fresh
    /// one that reflects them end equal.
    #[test]
    fn a_mixer_that_reflects_channel_effects_ends_as_the_one_that_sent_them() {
        let moves = [
            (
                Action::ChannelFxSelect {
                    channel: 1,
                    slot: 2,
                },
                Trigger::Press,
            ),
            (Action::MixerFxOn { channel: 1 }, Trigger::Set(1.0)),
            (Action::Filter { channel: 1 }, Trigger::Set(0.8)),
            (Action::Filter { channel: 3 }, Trigger::Set(0.2)),
            (Action::MixerFxOn { channel: 3 }, Trigger::Set(0.0)),
        ];
        let mut sender = MixerView::new();
        let mut out = Vec::new();
        for (action, trigger) in moves {
            sender.apply(action, trigger, &mut out);
        }
        sender.color_parameter = 0.3;
        out.push(Command::Fx(FxCommand::MixerFxParameter(0.3)));
        let mut reflecting = MixerView::new();
        for c in &out {
            match c {
                Command::Mixer(m) => reflecting.reflect(m),
                Command::Fx(f) => reflecting.reflect_fx(f),
                _ => {}
            }
        }
        assert_eq!(reflecting.status(), sender.status());
    }
}
