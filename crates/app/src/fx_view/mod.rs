pub(crate) mod hints;
mod pattern;
mod placement;
mod touch;
pub(crate) use touch::Decks;

use crate::widgets::StyledMenu;
use std::collections::HashMap;

use eframe::egui::{self, RichText, Ui};
use fades_engine::{
    Command, DECKS, EffectKind, FX_SLOTS, FX_UNITS, FxCommand, FxMode, FxRouting, create_effect,
};

use fades_control::{Action, Trigger};

use crate::i18n::tr;
use crate::kits::KitLibrary;
use crate::search_combo::{Entry, search_select};
use crate::theme;
use crate::widgets::{self, knob};
pub use pattern::resolution_label;
use pattern::{PatternControls, PatternStatus};

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct UnitStatus {
    controls: UnitControls,
    pattern: PatternStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct UnitControls {
    mode: FxMode,
    on: bool,
    dry_wet: f32,
    kinds: [EffectKind; FX_SLOTS],
    amounts: [f32; FX_SLOTS],
    slot_on: [bool; FX_SLOTS],
    params: [f32; 3],
    buttons: [bool; 3],
    assign: [bool; DECKS],
}

impl Default for UnitControls {
    fn default() -> Self {
        Self {
            mode: FxMode::Group,
            on: false,
            dry_wet: 1.0,
            kinds: [EffectKind::None; FX_SLOTS],
            amounts: [0.0; FX_SLOTS],
            slot_on: [false; FX_SLOTS],
            params: [0.0; 3],
            buttons: [false; 3],
            assign: [false; DECKS],
        }
    }
}

pub fn mode_name(mode: FxMode) -> &'static str {
    match mode {
        FxMode::Group => "Group",
        FxMode::Single => "Single",
        FxMode::DrumMachine => "Drum Machine",
    }
}

/// The modes a unit can take: the drum machine only while it is on.
pub fn modes(drum_machine: bool) -> &'static [FxMode] {
    const ALL: [FxMode; 3] = [FxMode::Group, FxMode::Single, FxMode::DrumMachine];
    if drum_machine { &ALL } else { &ALL[..2] }
}

/// The effect list of a slot: "none" first (left out while searching), then
/// the chosen effects.
fn effect_entries(selection: &[EffectKind], current: EffectKind) -> Vec<Entry<EffectKind>> {
    let entry = |k: EffectKind| Entry::item(k, k.info().name, k == current);
    std::iter::once(entry(EffectKind::None).hidden_while_searching())
        .chain(selection.iter().copied().map(entry))
        .collect()
}

const SINGLE_SELECTOR: usize = 9;

const SEARCH_LIST_MAX: f32 = 260.0;

const COMPACT_HEADER: f32 = 66.0;
const UNIT_HEADER: f32 = 72.0;
/// The widest an effect slot gets: room for the longest effect name, no more.
const SLOT_MAX: f32 = 130.0;

#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Snapshot {
    pub amount: Option<f32>,
    pub slot_on: Option<bool>,
    pub single: Option<SingleSnapshot>,
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SingleSnapshot {
    pub params: [f32; 3],
    pub buttons: [bool; 3],
    pub dry_wet: f32,
    pub on: bool,
}

/// One side of the FX row as drawn: its card and the units inside it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrawnSide {
    pub card: egui::Rect,
    pub units: egui::Rect,
}

impl Default for DrawnSide {
    fn default() -> Self {
        Self {
            card: egui::Rect::NOTHING,
            units: egui::Rect::NOTHING,
        }
    }
}

pub struct FxView {
    units: [UnitControls; FX_UNITS],
    routing: [FxRouting; FX_UNITS],
    sample_rate: u32,
    pub selection: Vec<EffectKind>,
    pub restore: bool,
    pub snapshots: HashMap<EffectKind, Snapshot>,
    pub kits: KitLibrary,
    patterns: [PatternControls; FX_UNITS],
    pub kit_choice: [String; FX_UNITS],
    pub natural_heights: [f32; 2],
    /// How wide each unit was last frame.
    natural_widths: [f32; FX_UNITS],
    /// Each side as drawn in the last frame.
    pub drawn: [DrawnSide; 2],
    /// Each unit as last drawn (a hidden unit keeps its last place).
    pub drawn_units: [egui::Rect; FX_UNITS],
    defaults: [KnobDefaults; FX_UNITS],
    /// Whether the drum machine feature is on.
    drum_machine: bool,
}

#[derive(Debug, Clone, Copy, Default)]
struct KnobDefaults {
    dry_wet: f32,
    knobs: [f32; 3],
}

impl FxView {
    pub fn new(sample_rate: u32, kits: KitLibrary) -> Self {
        let mut units = [UnitControls::default(); FX_UNITS];
        for (u, kinds) in [
            [EffectKind::Delay, EffectKind::Reverb, EffectKind::Phaser],
            [EffectKind::Flanger, EffectKind::Gater, EffectKind::LoFi],
        ]
        .into_iter()
        .enumerate()
        {
            units[u].kinds = kinds;
            units[u].amounts = kinds.map(|k| k.info().neutral_amount);
            units[u].assign[u] = true;
        }
        Self {
            units,
            routing: [FxRouting::Insert; FX_UNITS],
            sample_rate,
            selection: EffectKind::ALL[1..].to_vec(),
            restore: false,
            snapshots: HashMap::new(),
            kits,
            patterns: std::array::from_fn(|_| PatternControls::new()),
            kit_choice: std::array::from_fn(|_| String::new()),
            natural_heights: [0.0; 2],
            natural_widths: [0.0; FX_UNITS],
            drawn: [DrawnSide::default(); 2],
            drawn_units: [egui::Rect::NOTHING; FX_UNITS],
            defaults: [KnobDefaults::default(); FX_UNITS],
            drum_machine: true,
        }
    }

    pub fn modes(&self) -> [FxMode; FX_UNITS] {
        self.units.map(|c| c.mode)
    }

    /// The modes a unit can take now: the drum machine only while it is
    /// on (the FX row's right-click panel offers these).
    pub fn mode_choices(&self) -> &'static [FxMode] {
        modes(self.drum_machine)
    }

    pub fn effects(&self) -> [[EffectKind; FX_SLOTS]; FX_UNITS] {
        self.units.map(|c| c.kinds)
    }

    pub fn set_effects(
        &mut self,
        effects: &[[EffectKind; FX_SLOTS]; FX_UNITS],
        out: &mut Vec<Command>,
    ) {
        for (u, kinds) in effects.iter().enumerate() {
            for (slot, &kind) in kinds.iter().enumerate() {
                if self.units[u].kinds[slot] != kind {
                    let single = self.units[u].mode == FxMode::Single && slot == 0;
                    self.change_effect(u, (!single).then_some(slot), kind, out);
                }
            }
        }
    }

    pub fn set_kit(&mut self, u: usize, id: &str, out: &mut Vec<Command>) {
        if u >= FX_UNITS || id.is_empty() || self.kit_ids()[u] == id {
            return;
        }
        if self.units[u].mode == FxMode::DrumMachine {
            self.load_kit(u, id, out);
        } else {
            id.clone_into(&mut self.kit_choice[u]);
        }
    }

    /// Switches the drum machine on or off; a unit showing it goes back to
    /// the group mode.
    pub fn set_drum_machine(&mut self, on: bool, out: &mut Vec<Command>) {
        self.drum_machine = on;
        if !on {
            for u in 0..FX_UNITS {
                if self.units[u].mode == FxMode::DrumMachine {
                    self.set_mode(u, FxMode::Group, out);
                }
            }
        }
    }

    pub fn set_mode(&mut self, u: usize, mode: FxMode, out: &mut Vec<Command>) {
        if u < FX_UNITS && self.units[u].mode != mode {
            self.units[u].mode = mode;
            out.push(Command::Fx(FxCommand::SetMode(u, mode)));
            self.ensure_kit(u, out);
        }
    }

    pub fn set_routing(&mut self, u: usize, routing: FxRouting, out: &mut Vec<Command>) {
        if u < FX_UNITS && self.routing[u] != routing {
            self.routing[u] = routing;
            out.push(Command::Fx(FxCommand::SetRouting(u, routing)));
        }
    }

    /// The unit's name and ON on one line. Its mode is picked in the FX
    /// row's right-click panel (`crate::fx_menu`).
    fn header(&mut self, ui: &mut Ui, u: usize, compact: bool, out: &mut Vec<Command>) {
        let name_size = if compact { 13.0 } else { 14.0 };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            self.title(ui, u, name_size, out);
        });
    }

    fn title(&mut self, ui: &mut Ui, u: usize, name_size: f32, out: &mut Vec<Command>) {
        let t = theme::get(ui.ctx());
        let name = ui
            .add(
                egui::Label::new(
                    RichText::new(format!("FX{}", u + 1))
                        .strong()
                        .size(name_size)
                        .color(t.text),
                )
                .sense(egui::Sense::click()),
            )
            .on_hover_text(tr("Right-click: save or load the snapshot"));
        name.styled_menu(|ui| {
            if ui.button(tr("Save Snapshot")).clicked() {
                self.store_snapshot(u);
                ui.close();
            }
            if ui.button(tr("Load Snapshot")).clicked() {
                self.load_snapshot(u, out);
                ui.close();
            }
        });
        let c = &mut self.units[u];
        let on = widgets::toggle(ui, "ON", c.on, t.accent);
        crate::learn_mode::tag(ui, on.rect, Action::FxOn { unit: u });
        if on.clicked() {
            c.on = !c.on;
            out.push(Command::Fx(FxCommand::SetOn(u, c.on)));
        }
    }

    fn dry_wet_label(&self, u: usize) -> &'static str {
        if self.routing[u] == FxRouting::Send {
            "RET"
        } else if self.modes()[u] == FxMode::DrumMachine {
            "VOL"
        } else {
            "D/W"
        }
    }

    fn assign_held(
        &mut self,
        channel: usize,
        unit: usize,
        trigger: Trigger,
        out: &mut Vec<Command>,
    ) {
        let on = match trigger {
            Trigger::Press => true,
            Trigger::Release => false,
            _ => return,
        };
        self.set_assign(unit, channel, on, out);
    }

    fn select_effect(&mut self, u: usize, slot: usize, trigger: Trigger, out: &mut Vec<Command>) {
        let single = match self.units[u].mode {
            FxMode::Group => false,
            FxMode::Single if slot == 0 => true,
            _ => return,
        };
        let list: Vec<EffectKind> = std::iter::once(EffectKind::None)
            .chain(self.selection.iter().copied())
            .collect();
        let Some(i) = effect_after(&list, self.units[u].kinds[slot], trigger) else {
            return;
        };
        self.change_effect(u, (!single).then_some(slot), list[i], out);
    }

    fn change_effect(
        &mut self,
        u: usize,
        slot: Option<usize>,
        kind: EffectKind,
        out: &mut Vec<Command>,
    ) {
        let index = slot.unwrap_or(0);
        self.took_effect(u, slot, kind);
        out.push(self.set_effect(u, index, kind));
        if self.restore && kind != EffectKind::None {
            match slot {
                Some(s) => self.recall_slot(u, s, out),
                None => self.recall_single(u, out),
            }
        }
    }

    /// Unit `u`'s `slot` took `kind` (`None`: the Single mode's effect): a
    /// slot's amount, or the Single effect's knobs and buttons, start at
    /// the effect's own.
    fn took_effect(&mut self, u: usize, slot: Option<usize>, kind: EffectKind) {
        let c = &mut self.units[u];
        let info = kind.info();
        if let Some(s) = slot {
            c.amounts[s] = info.neutral_amount;
        } else {
            c.params = info.defaults;
            c.buttons = [false; 3];
        }
        c.kinds[slot.unwrap_or(0)] = kind;
    }

    /// Shows a move the view did not make itself (a set playing back), as
    /// if it had made it; sends nothing. The mixer's channel effects are
    /// the mixer view's (`MixerView::reflect_fx`).
    pub fn reflect(&mut self, command: &FxCommand) {
        let unit = |u: usize| u < FX_UNITS;
        match command {
            FxCommand::SetMode(u, mode) if unit(*u) => self.units[*u].mode = *mode,
            FxCommand::SetRouting(u, routing) if unit(*u) => self.routing[*u] = *routing,
            FxCommand::SetOn(u, on) if unit(*u) => self.units[*u].on = *on,
            FxCommand::SetDryWet(u, v) if unit(*u) => self.units[*u].dry_wet = v.clamp(0.0, 1.0),
            FxCommand::SetEffect {
                unit: u,
                slot,
                effects,
            } if unit(*u) && *slot < FX_SLOTS => {
                let single = self.units[*u].mode == FxMode::Single && *slot == 0;
                self.took_effect(*u, (!single).then_some(*slot), effects[0].kind());
            }
            FxCommand::SetAmount(u, s, v) if unit(*u) && *s < FX_SLOTS => {
                self.units[*u].amounts[*s] = v.clamp(0.0, 1.0);
            }
            FxCommand::SetSlotOn(u, s, on) if unit(*u) && *s < FX_SLOTS => {
                self.units[*u].slot_on[*s] = *on;
            }
            FxCommand::SetParam(u, i, v) if unit(*u) && *i < 3 => {
                self.units[*u].params[*i] = v.clamp(0.0, 1.0);
            }
            FxCommand::SetButton(u, i, on) if unit(*u) && *i < 3 => {
                self.units[*u].buttons[*i] = *on;
            }
            FxCommand::Assign {
                channel,
                unit: u,
                on,
            } if unit(*u) && *channel < DECKS => self.units[*u].assign[*channel] = *on,
            other => self.reflect_pattern(other),
        }
    }

    pub fn store_snapshot(&mut self, u: usize) {
        let Some(c) = self.units.get(u).copied() else {
            return;
        };
        match c.mode {
            FxMode::Single if c.kinds[0] != EffectKind::None => {
                let mut buttons = c.buttons;
                if c.kinds[0].mirrored() {
                    buttons[0] = false;
                }
                self.snapshots.entry(c.kinds[0]).or_default().single = Some(SingleSnapshot {
                    params: c.params,
                    buttons,
                    dry_wet: c.dry_wet,
                    on: c.on,
                });
            }
            FxMode::Group => {
                for s in 0..FX_SLOTS {
                    if c.kinds[s] != EffectKind::None {
                        let snap = self.snapshots.entry(c.kinds[s]).or_default();
                        snap.amount = Some(c.amounts[s]);
                        snap.slot_on = Some(c.slot_on[s]);
                    }
                }
            }
            _ => {}
        }
    }

    pub fn load_snapshot(&mut self, u: usize, out: &mut Vec<Command>) {
        match self.units.get(u).map(|c| c.mode) {
            Some(FxMode::Single) => self.recall_single(u, out),
            Some(FxMode::Group) => {
                for s in 0..FX_SLOTS {
                    self.recall_slot(u, s, out);
                }
            }
            _ => {}
        }
    }

    fn recall_single(&mut self, u: usize, out: &mut Vec<Command>) {
        let kind = self.units[u].kinds[0];
        if kind == EffectKind::None {
            return;
        }
        let snap = self.snapshots.get(&kind).and_then(|s| s.single);
        let c = &mut self.units[u];
        let mut send = |command| out.push(Command::Fx(command));
        if let Some(snap) = snap {
            c.params = snap.params;
            c.buttons = snap.buttons;
            c.dry_wet = snap.dry_wet;
            c.on = snap.on;
            self.defaults[u] = KnobDefaults {
                dry_wet: snap.dry_wet,
                knobs: snap.params,
            };
            send(FxCommand::SetDryWet(u, c.dry_wet));
            send(FxCommand::SetOn(u, c.on));
        } else {
            c.params = kind.info().defaults;
            c.buttons = [false; 3];
        }
        for i in 0..3 {
            send(FxCommand::SetParam(u, i, c.params[i]));
            send(FxCommand::SetButton(u, i, c.buttons[i]));
        }
    }

    fn recall_slot(&mut self, u: usize, s: usize, out: &mut Vec<Command>) {
        let kind = self.units[u].kinds[s];
        if kind == EffectKind::None {
            return;
        }
        let snap = self.snapshots.get(&kind).copied().unwrap_or_default();
        if let Some(amount) = snap.amount {
            self.defaults[u].knobs[s] = amount;
        }
        let c = &mut self.units[u];
        c.amounts[s] = snap.amount.unwrap_or(kind.info().neutral_amount);
        out.push(Command::Fx(FxCommand::SetAmount(u, s, c.amounts[s])));
        if let Some(on) = snap.slot_on {
            c.slot_on[s] = on;
            out.push(Command::Fx(FxCommand::SetSlotOn(u, s, on)));
        }
    }

    fn press_button(&mut self, u: usize, i: usize, out: &mut Vec<Command>) {
        let c = &mut self.units[u];
        if i == 0 && c.kinds[0].mirrored() {
            self.load_snapshot(u, out);
            return;
        }
        c.buttons[i] = !c.buttons[i];
        out.push(Command::Fx(FxCommand::SetButton(u, i, c.buttons[i])));
    }

    pub fn status(&self) -> [UnitStatus; FX_UNITS] {
        std::array::from_fn(|u| UnitStatus {
            controls: self.units[u],
            pattern: self.patterns[u].status(),
        })
    }

    pub fn restore(&mut self, status: &[UnitStatus; FX_UNITS], out: &mut Vec<Command>) {
        for (u, saved) in status.iter().enumerate() {
            self.units[u] = saved.controls;
            if saved.controls.mode == FxMode::DrumMachine {
                self.patterns[u].clear_kit();
                self.ensure_kit(u, out);
                self.patterns[u].restore(&saved.pattern);
                self.units[u].dry_wet = saved.controls.dry_wet;
            }
        }
    }

    /// Each unit's routing (not in `status`: a setting of the units).
    pub fn routings(&self) -> [FxRouting; FX_UNITS] {
        self.routing
    }

    /// Puts `routing` back in the view; `all_commands` sends it.
    pub fn restore_routings(&mut self, routing: [FxRouting; FX_UNITS]) {
        self.routing = routing;
    }

    pub fn initial_commands(&self) -> Vec<Command> {
        let mut out = Vec::new();
        for (u, unit) in self.units.iter().enumerate() {
            for (slot, &kind) in unit.kinds.iter().enumerate() {
                if kind != EffectKind::None {
                    out.push(self.set_effect(u, slot, kind));
                }
            }
            for (deck, &on) in unit.assign.iter().enumerate() {
                if on {
                    out.push(Command::Fx(FxCommand::Assign {
                        channel: deck,
                        unit: u,
                        on,
                    }));
                }
            }
        }
        out
    }

    pub fn all_commands(&mut self) -> Vec<Command> {
        let mut out = self.initial_commands();
        for (u, c) in self.units.iter().enumerate() {
            let mut send = |cmd: FxCommand| out.push(Command::Fx(cmd));
            send(FxCommand::SetRouting(u, self.routing[u]));
            send(FxCommand::SetMode(u, c.mode));
            send(FxCommand::SetOn(u, c.on));
            send(FxCommand::SetDryWet(u, c.dry_wet));
            // Every channel, the ones off too: the engine may still hold
            // the assignment the app started with.
            for (channel, &on) in c.assign.iter().enumerate() {
                send(FxCommand::Assign {
                    channel,
                    unit: u,
                    on,
                });
            }
            for slot in 0..FX_SLOTS {
                send(FxCommand::SetAmount(u, slot, c.amounts[slot]));
                send(FxCommand::SetSlotOn(u, slot, c.slot_on[slot]));
            }
            for i in 0..3 {
                send(FxCommand::SetParam(u, i, c.params[i]));
                send(FxCommand::SetButton(u, i, c.buttons[i]));
            }
        }
        self.pattern_commands(&mut out);
        out
    }

    fn set_effect(&self, unit: usize, slot: usize, kind: EffectKind) -> Command {
        Command::Fx(FxCommand::SetEffect {
            unit,
            slot,
            effects: std::array::from_fn(|_| create_effect(kind, self.sample_rate)),
        })
    }

    pub fn side(&mut self, ui: &mut Ui, side: usize, units: usize, out: &mut Vec<Command>) -> f32 {
        let units = units.min(FX_UNITS);
        let card = theme::card(&theme::get(ui.ctx()))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                self.side_units(ui, side, units, out);
                let natural = ui.min_rect().height();
                if (natural - self.natural_heights[side]).abs() > 0.5 {
                    // The other side pads to this height from its next frame.
                    ui.ctx().request_repaint();
                }
                self.natural_heights[side] = natural;
                widgets::pad_to_height(ui, self.natural_heights[1 - side]);
            })
            .response
            .rect;
        self.drawn[side].card = card;
        card.height()
    }

    /// A side's units, each laid out over its whole room whatever its
    /// place, so that what it measures never depends on where it sat: the
    /// right side's units sit against the right end of their rooms (the
    /// card's right edge), placed by the width they took last frame. A unit
    /// that changes width (Single and Group) is in place on the next frame,
    /// which is asked for at once. With 4 units a side's two go side by
    /// side, full size, when the card holds both at their normal width, and
    /// compact one over the other otherwise.
    fn side_units(&mut self, ui: &mut Ui, side: usize, units: usize, out: &mut Vec<Command>) {
        let full = ui.available_width();
        let gap = ui.spacing().item_spacing.x;
        let shown = side_unit_list(side, units);
        let widths: Vec<f32> = shown.iter().map(|&u| self.natural_widths[u]).collect();
        let spots = placement::spots(side, full, &widths, unit_width(gap), gap);
        let stacked = spots.iter().any(|s| s.row > 0);
        let mut rows = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(ui.available_rect_before_wrap())
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        let mut drawn = egui::Rect::NOTHING;
        let row_count = spots.iter().map(|s| s.row + 1).max().unwrap_or(0);
        for row in 0..row_count {
            if row > 0 {
                rows.separator();
            }
            let left = rows.available_rect_before_wrap().left();
            let mut line = egui::Rect::NOTHING;
            for (&u, &spot) in shown.iter().zip(&spots).filter(|(_, s)| s.row == row) {
                let (placed, kept) = self.place_unit(&mut rows, u, (left, spot), stacked, out);
                drawn = drawn.union(placed);
                line = line.union(kept);
            }
            rows.advance_cursor_after_rect(line);
            row_dividers(&rows, (left, line), &spots, row, gap);
        }
        let kept = rows.min_rect();
        ui.advance_cursor_after_rect(kept);
        self.drawn[side].units = if drawn.is_finite() { drawn } else { kept };
    }

    /// Unit `u` at `spot` of the row whose rooms start at `left`: its rect
    /// as drawn, and as kept in the card. Sitting further right than its
    /// room's start and wider than last frame, the part past its room waits
    /// for the next frame instead of widening the card.
    fn place_unit(
        &mut self,
        rows: &mut Ui,
        u: usize,
        (left, spot): (f32, placement::Spot),
        compact: bool,
        out: &mut Vec<Command>,
    ) -> (egui::Rect, egui::Rect) {
        let mut room = rows.available_rect_before_wrap();
        room.min.x = left + spot.x;
        room.max.x = room.min.x + spot.room_width;
        let end = left + spot.room_left + spot.room_width;
        let mut child = rows.new_child(
            egui::UiBuilder::new()
                .max_rect(room)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        if spot.shifted() {
            let mut clip = child.clip_rect();
            clip.max.x = clip.max.x.min(end);
            child.set_clip_rect(clip);
        }
        if compact {
            self.compact_unit(&mut child, u, out);
        } else {
            self.unit(&mut child, u, out);
        }
        let placed = child.min_rect();
        let mut kept = placed;
        if spot.shifted() {
            kept.max.x = kept.max.x.min(end);
        }
        if (placed.width() - self.natural_widths[u]).abs() > 0.5 {
            rows.ctx().request_repaint();
        }
        self.natural_widths[u] = placed.width();
        self.drawn_units[u] = placed;
        (placed, kept)
    }

    fn compact_unit(&mut self, ui: &mut Ui, u: usize, out: &mut Vec<Command>) {
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(COMPACT_HEADER);
                self.header(ui, u, true, out);
            });
            self.compact_rest(ui, u, out);
        });
    }

    /// What a compact unit has beside its header: the dry/wet knob and the
    /// controls of its mode.
    fn compact_rest(&mut self, ui: &mut Ui, u: usize, out: &mut Vec<Command>) {
        {
            let label = self.dry_wet_label(u);
            let c = &mut self.units[u];
            let dry_wet = widgets::knob_compact(ui, &mut c.dry_wet, 0.0..=1.0, 1.0, label);
            crate::learn_mode::tag(ui, dry_wet.rect, Action::FxDryWet { unit: u });
            if dry_wet.changed() {
                out.push(Command::Fx(FxCommand::SetDryWet(u, c.dry_wet)));
            }
            // Single shows the effect selector plus up to three parameters.
            let columns = match self.units[u].mode {
                FxMode::Single => FX_SLOTS + 1,
                FxMode::Group | FxMode::DrumMachine => FX_SLOTS,
            };
            let gap = ui.spacing().item_spacing.x;
            let slot_width = ((ui.available_width() - gap * (columns - 1) as f32) / columns as f32)
                .clamp(60.0, SLOT_MAX);
            match self.units[u].mode {
                FxMode::Group => {
                    for slot in 0..FX_SLOTS {
                        self.compact_slot(ui, u, slot, slot_width, out);
                    }
                }
                FxMode::Single => self.compact_single(ui, u, slot_width, out),
                FxMode::DrumMachine => {
                    let width = ui.available_width();
                    self.pattern_compact(ui, u, width, out);
                }
            }
        }
    }

    fn compact_slot(
        &mut self,
        ui: &mut Ui,
        u: usize,
        slot: usize,
        width: f32,
        out: &mut Vec<Command>,
    ) {
        ui.vertical(|ui| {
            ui.set_width(width);
            let c = &mut self.units[u];
            let kind = c.kinds[slot];
            ui.add_enabled_ui(kind != EffectKind::None, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    ui.spacing_mut().slider_width = (width - 22.0).max(20.0);
                    let slider = widgets::rail_slider(
                        ui,
                        egui::Slider::new(&mut c.amounts[slot], 0.0..=1.0)
                            .show_value(false)
                            .trailing_fill(true),
                    )
                    .on_hover_text(hints::amount_hint());
                    crate::learn_mode::tag(
                        ui,
                        slider.rect,
                        Action::FxKnob {
                            unit: u,
                            knob: slot,
                        },
                    );
                    if slider.changed() {
                        out.push(Command::Fx(FxCommand::SetAmount(u, slot, c.amounts[slot])));
                    }
                    if slider.double_clicked() {
                        c.amounts[slot] = kind.info().neutral_amount;
                        out.push(Command::Fx(FxCommand::SetAmount(u, slot, c.amounts[slot])));
                    }
                    let t = theme::get(ui.ctx());
                    let dot = widgets::dot(ui, c.slot_on[slot], t.accent, "Effect on / off");
                    let button = Action::FxButton {
                        unit: u,
                        button: slot,
                    };
                    crate::learn_mode::tag(ui, dot.rect, button);
                    if dot.clicked() {
                        c.slot_on[slot] = !c.slot_on[slot];
                        out.push(Command::Fx(FxCommand::SetSlotOn(u, slot, c.slot_on[slot])));
                    }
                });
            });
            let current = self.units[u].kinds[slot];
            if let Some(kind) = self.effect_combo(ui, (u, slot), current, width - 8.0) {
                self.change_effect(u, Some(slot), kind, out);
            }
        });
    }

    fn compact_single(&mut self, ui: &mut Ui, u: usize, slot_width: f32, out: &mut Vec<Command>) {
        ui.vertical(|ui| {
            ui.set_width(slot_width);
            let current = self.units[u].kinds[0];
            if let Some(kind) =
                self.effect_combo(ui, (u, SINGLE_SELECTOR), current, slot_width - 8.0)
            {
                self.change_effect(u, None, kind, out);
            }
        });
        let c = &mut self.units[u];
        let kind = c.kinds[0];
        let info = kind.info();
        let mut pressed = None;
        for i in 0..3 {
            if info.params[i].is_empty() && info.buttons[i].is_empty() {
                continue;
            }
            ui.vertical(|ui| {
                ui.set_width(slot_width);
                ui.spacing_mut().slider_width = (slot_width - 22.0).max(20.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if !info.params[i].is_empty() {
                        let slider = widgets::rail_slider(
                            ui,
                            egui::Slider::new(&mut c.params[i], 0.0..=1.0).show_value(false),
                        )
                        .on_hover_text(hints::param_hint(kind, info.params[i]));
                        crate::learn_mode::tag(
                            ui,
                            slider.rect,
                            Action::FxKnob { unit: u, knob: i },
                        );
                        if slider.changed() {
                            out.push(Command::Fx(FxCommand::SetParam(u, i, c.params[i])));
                        }
                    }
                    if !info.buttons[i].is_empty() {
                        let t = theme::get(ui.ctx());
                        let hint = hints::button_hint(kind, info.buttons[i]);
                        let dot = widgets::dot(ui, c.buttons[i], t.accent, hint);
                        let action = Action::FxButton { unit: u, button: i };
                        crate::learn_mode::tag(ui, dot.rect, action);
                        if dot.clicked() {
                            pressed = Some(i);
                        }
                    }
                });
                crate::toolkit::text::caption(ui, info.params[i]);
            });
        }
        if let Some(i) = pressed {
            self.press_button(u, i, out);
        }
    }

    fn unit(&mut self, ui: &mut Ui, u: usize, out: &mut Vec<Command>) {
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(UNIT_HEADER);
                self.header(ui, u, false, out);
            });
            let label = self.dry_wet_label(u);
            let c = &mut self.units[u];
            let dry_wet = knob(ui, &mut c.dry_wet, 0.0..=1.0, 1.0, label);
            crate::learn_mode::tag(ui, dry_wet.rect, Action::FxDryWet { unit: u });
            if dry_wet.changed() {
                out.push(Command::Fx(FxCommand::SetDryWet(u, c.dry_wet)));
            }
            widgets::divider(ui, 60.0);
            let gap = ui.spacing().item_spacing.x;
            let slot_width = ((ui.available_width() - gap * (FX_SLOTS - 1) as f32)
                / FX_SLOTS as f32)
                .clamp(90.0, SLOT_MAX);
            match self.units[u].mode {
                FxMode::Group => {
                    for slot in 0..FX_SLOTS {
                        self.group_slot(ui, u, slot, slot_width, out);
                    }
                }
                FxMode::Single => self.single(ui, u, slot_width, out),
                FxMode::DrumMachine => {
                    let width = ui.available_width();
                    self.pattern_full(ui, u, width, out);
                }
            }
        });
    }

    fn effect_combo(
        &self,
        ui: &mut Ui,
        id: (usize, usize),
        current: EffectKind,
        width: f32,
    ) -> Option<EffectKind> {
        let entries = effect_entries(&self.selection, current);
        let (response, picked) =
            search_select(("fx", id.0, id.1), current.short_name(), width, &entries)
                .compact()
                .truncate()
                .max_height(SEARCH_LIST_MAX)
                .show(ui);
        if current.short_name() != current.info().name {
            response.on_hover_text(current.info().name);
        }
        picked.filter(|&k| k != current)
    }

    fn group_slot(
        &mut self,
        ui: &mut Ui,
        u: usize,
        slot: usize,
        width: f32,
        out: &mut Vec<Command>,
    ) {
        ui.vertical(|ui| {
            ui.set_width(width);
            let current = self.units[u].kinds[slot];
            if let Some(kind) = self.effect_combo(ui, (u, slot), current, width - 8.0) {
                self.change_effect(u, Some(slot), kind, out);
            }
            let c = &mut self.units[u];
            let kind = c.kinds[slot];
            ui.add_enabled_ui(kind != EffectKind::None, |ui| {
                ui.horizontal(|ui| {
                    let amount = knob(
                        ui,
                        &mut c.amounts[slot],
                        0.0..=1.0,
                        kind.info().neutral_amount,
                        "AMOUNT",
                    )
                    .on_hover_text(hints::amount_hint());
                    crate::learn_mode::tag(
                        ui,
                        amount.rect,
                        Action::FxKnob {
                            unit: u,
                            knob: slot,
                        },
                    );
                    if amount.changed() {
                        out.push(Command::Fx(FxCommand::SetAmount(u, slot, c.amounts[slot])));
                    }
                    let t = theme::get(ui.ctx());
                    let on = widgets::toggle(ui, "ON", c.slot_on[slot], t.accent);
                    let button = Action::FxButton {
                        unit: u,
                        button: slot,
                    };
                    crate::learn_mode::tag(ui, on.rect, button);
                    if on.clicked() {
                        c.slot_on[slot] = !c.slot_on[slot];
                        out.push(Command::Fx(FxCommand::SetSlotOn(u, slot, c.slot_on[slot])));
                    }
                });
            });
        });
    }

    /// The effect on the left, its three knobs (each with its button under
    /// it) on the right.
    fn single(&mut self, ui: &mut Ui, u: usize, slot_width: f32, out: &mut Vec<Command>) {
        ui.horizontal_top(|ui| {
            let current = self.units[u].kinds[0];
            if let Some(kind) =
                self.effect_combo(ui, (u, SINGLE_SELECTOR), current, slot_width - 8.0)
            {
                self.change_effect(u, None, kind, out);
            }
            let c = &mut self.units[u];
            let kind = c.kinds[0];
            let info = kind.info();
            let mut pressed = None;
            ui.horizontal(|ui| {
                for i in 0..3 {
                    if info.params[i].is_empty() && info.buttons[i].is_empty() {
                        continue;
                    }
                    ui.vertical(|ui| {
                        if !info.params[i].is_empty() {
                            let param = knob(
                                ui,
                                &mut c.params[i],
                                0.0..=1.0,
                                info.defaults[i],
                                info.params[i],
                            )
                            .on_hover_text(hints::param_hint(kind, info.params[i]));
                            crate::learn_mode::tag(
                                ui,
                                param.rect,
                                Action::FxKnob { unit: u, knob: i },
                            );
                            if param.changed() {
                                out.push(Command::Fx(FxCommand::SetParam(u, i, c.params[i])));
                            }
                        }
                        if !info.buttons[i].is_empty() {
                            let accent = theme::get(ui.ctx()).accent;
                            let button = widgets::toggle(ui, info.buttons[i], c.buttons[i], accent)
                                .on_hover_text(hints::button_hint(kind, info.buttons[i]));
                            let action = Action::FxButton { unit: u, button: i };
                            crate::learn_mode::tag(ui, button.rect, action);
                            if button.clicked() {
                                pressed = Some(i);
                            }
                        }
                    });
                }
            });
            if let Some(i) = pressed {
                self.press_button(u, i, out);
            }
        });
    }
}

impl FxView {
    /// Moves the time, size or rate knob of a Single unit's effect.
    fn apply_time(&mut self, action: Action, trigger: Trigger, out: &mut Vec<Command>) -> bool {
        let Action::FxTime { unit } = action else {
            return false;
        };
        let Some(c) = self.units.get(unit) else {
            return false;
        };
        if c.mode == FxMode::Single
            && let Some(knob) = c.kinds[0].time_knob()
        {
            return self.apply(Action::FxKnob { unit, knob }, trigger, out);
        }
        true
    }

    pub fn apply(&mut self, action: Action, trigger: Trigger, out: &mut Vec<Command>) -> bool {
        if self.apply_pattern(action, trigger, out) || self.apply_time(action, trigger, out) {
            return true;
        }
        let trigger = match (trigger, action) {
            (Trigger::Reset, Action::FxDryWet { unit }) if unit < FX_UNITS => {
                Trigger::Set(self.defaults[unit].dry_wet)
            }
            (Trigger::Reset, Action::FxKnob { unit, knob }) if unit < FX_UNITS && knob < 3 => {
                Trigger::Set(self.defaults[unit].knobs[knob])
            }
            (t, _) => t,
        };
        let level = |current: f32| match trigger {
            Trigger::Set(v) => Some(v.clamp(0.0, 1.0)),
            Trigger::Delta(d) => Some((current + d / 64.0).clamp(0.0, 1.0)),
            Trigger::Press | Trigger::Release | Trigger::Reset => None,
        };
        let pressed = trigger == Trigger::Press;
        let mut send = |c: FxCommand| out.push(Command::Fx(c));
        match action {
            Action::FxOn { unit } if unit < FX_UNITS => {
                let c = &mut self.units[unit];
                if let Some(on) = switched(c.on, trigger) {
                    c.on = on;
                    send(FxCommand::SetOn(unit, c.on));
                }
            }
            Action::FxDryWet { unit } if unit < FX_UNITS => {
                if let Some(v) = level(self.units[unit].dry_wet) {
                    self.units[unit].dry_wet = v;
                    send(FxCommand::SetDryWet(unit, v));
                }
            }
            Action::FxKnob { unit, knob } if unit < FX_UNITS && knob < 3 => {
                let c = &mut self.units[unit];
                match c.mode {
                    FxMode::Group => {
                        if let Some(v) = level(c.amounts[knob]) {
                            c.amounts[knob] = v;
                            send(FxCommand::SetAmount(unit, knob, v));
                        }
                    }
                    FxMode::Single => {
                        if let Some(v) = level(c.params[knob]) {
                            c.params[knob] = v;
                            send(FxCommand::SetParam(unit, knob, v));
                        }
                    }
                    FxMode::DrumMachine => {}
                }
            }
            Action::FxAssign { channel, unit } if unit < FX_UNITS && channel < 4 => {
                let c = &mut self.units[unit];
                if let Some(on) = switched(c.assign[channel], trigger) {
                    c.assign[channel] = on;
                    send(FxCommand::Assign {
                        channel,
                        unit,
                        on: c.assign[channel],
                    });
                }
            }
            Action::FxAssignHeld { channel, unit } if unit < FX_UNITS && channel < 4 => {
                self.assign_held(channel, unit, trigger, out);
            }
            Action::FxButton { unit, button } if unit < FX_UNITS && button < 3 => {
                let c = &mut self.units[unit];
                match c.mode {
                    FxMode::Group => {
                        if let Some(on) = switched(c.slot_on[button], trigger) {
                            c.slot_on[button] = on;
                            send(FxCommand::SetSlotOn(unit, button, on));
                        }
                    }
                    FxMode::Single if pressed => self.press_button(unit, button, out),
                    FxMode::Single | FxMode::DrumMachine => {}
                }
            }
            Action::FxSelect { unit, slot } if unit < FX_UNITS && slot < FX_SLOTS => {
                self.select_effect(unit, slot, trigger, out);
            }
            Action::FxLfoReset if pressed => out.push(Command::Fx(FxCommand::LfoReset)),
            Action::FxSnapshotStore { unit } if unit < FX_UNITS => {
                if pressed {
                    self.store_snapshot(unit);
                }
            }
            Action::FxSnapshotLoad { unit } if unit < FX_UNITS => {
                if pressed {
                    self.load_snapshot(unit, out);
                }
            }
            Action::FxMode { unit } if unit < FX_UNITS => {
                if let Some(mode) = mode_after(self.units[unit].mode, trigger, self.drum_machine) {
                    self.set_mode(unit, mode, out);
                }
            }
            _ => return false,
        }
        true
    }
}

/// The units a side shows out of `units`: with 4, units 1 and 3 on the
/// left, 2 and 4 on the right; otherwise its own one, if there is one.
fn side_unit_list(side: usize, units: usize) -> Vec<usize> {
    if units >= 4 {
        vec![side, side + 2]
    } else if side < units {
        vec![side]
    } else {
        Vec::new()
    }
}

/// The lines between row `row`'s units side by side: their rooms start at
/// `left`, `line` is their span.
fn row_dividers(
    ui: &Ui,
    (left, line): (f32, egui::Rect),
    spots: &[placement::Spot],
    row: usize,
    gap: f32,
) {
    let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
    for spot in spots.iter().filter(|s| s.row == row).skip(1) {
        let x = left + spot.room_left - placement::between(gap) / 2.0;
        ui.painter().vline(x, line.y_range(), stroke);
    }
}

/// A full unit's normal width: every effect slot at [`SLOT_MAX`], items
/// `gap` apart.
fn unit_width(gap: f32) -> f32 {
    let items = UNIT_HEADER
        + crate::toolkit::knob::width(crate::toolkit::knob::DIAMETER)
        + widgets::DIVIDER_WIDTH
        + FX_SLOTS as f32 * SLOT_MAX;
    items + (FX_SLOTS + 2) as f32 * gap
}

fn mode_after(current: FxMode, trigger: Trigger, drum_machine: bool) -> Option<FxMode> {
    let modes = modes(drum_machine);
    let steps = match trigger {
        Trigger::Delta(steps) => steps.round() as i32,
        Trigger::Press => 1,
        _ => return None,
    };
    let at = modes.iter().position(|&m| m == current).unwrap_or(0) as i32;
    let count = modes.len() as i32;
    (steps != 0).then(|| modes[(at + steps).rem_euclid(count) as usize])
}

fn switched(current: bool, trigger: Trigger) -> Option<bool> {
    match trigger {
        Trigger::Press => Some(!current),
        Trigger::Set(v) => Some(v > 0.5),
        _ => None,
    }
}

fn effect_after(list: &[EffectKind], current: EffectKind, trigger: Trigger) -> Option<usize> {
    let n = list.len();
    let at = list.iter().position(|k| *k == current).unwrap_or(0);
    match trigger {
        Trigger::Delta(d) if d.round() != 0.0 => {
            Some((at as i64 + d.round() as i64).rem_euclid(n as i64) as usize)
        }
        Trigger::Set(v) => Some(((v.clamp(0.0, 1.0) * (n - 1) as f32).round() as usize).min(n - 1)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_units_put_one_and_three_left_two_and_four_right() {
        assert_eq!(side_unit_list(0, 4), [0, 2]);
        assert_eq!(side_unit_list(1, 4), [1, 3]);
        assert_eq!(side_unit_list(0, 2), [0]);
        assert_eq!(side_unit_list(1, 2), [1]);
        assert_eq!(side_unit_list(1, 1), Vec::<usize>::new());
    }

    #[test]
    fn a_full_unit_is_as_wide_as_its_parts() {
        // Header 72, knob 40, divider 9, three slots of 130, five gaps.
        assert!((unit_width(6.0) - 541.0).abs() < f32::EPSILON);
    }

    #[test]
    fn the_unit_mode_selector_wraps_round() {
        assert_eq!(
            mode_after(FxMode::Group, Trigger::Press, true),
            Some(FxMode::Single)
        );
        assert_eq!(
            mode_after(FxMode::DrumMachine, Trigger::Delta(1.0), true),
            Some(FxMode::Group)
        );
        assert_eq!(
            mode_after(FxMode::Group, Trigger::Delta(-1.0), true),
            Some(FxMode::DrumMachine)
        );
        assert_eq!(mode_after(FxMode::Single, Trigger::Release, true), None);
    }

    #[test]
    fn without_the_drum_machine_the_mode_cycles_between_two() {
        assert_eq!(
            mode_after(FxMode::Single, Trigger::Press, false),
            Some(FxMode::Group)
        );
        assert_eq!(
            mode_after(FxMode::Group, Trigger::Delta(-1.0), false),
            Some(FxMode::Single)
        );
    }

    fn fx(out: &[Command]) -> Vec<String> {
        out.iter()
            .filter_map(|c| match c {
                Command::Fx(FxCommand::SetEffect { unit, slot, .. }) => {
                    Some(format!("SetEffect({unit}, {slot})"))
                }
                Command::Fx(f) => Some(format!("{f:?}")),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn units_start_on_decks_a_and_b() {
        let v = FxView::new(48_000, KitLibrary::none());
        let init = fx(&v.initial_commands());
        assert!(init.contains(&"Assign { channel: 0, unit: 0, on: true }".to_owned()));
        assert!(init.contains(&"Assign { channel: 1, unit: 1, on: true }".to_owned()));
        assert_eq!(
            init.iter().filter(|c| c.starts_with("SetEffect")).count(),
            6
        );
    }

    #[test]
    fn switch_positions_set_buttons() {
        let mut v = FxView::new(48_000, KitLibrary::none());
        let mut out = Vec::new();
        let on = Action::FxOn { unit: 0 };
        v.apply(on, Trigger::Set(1.0), &mut out);
        v.apply(on, Trigger::Set(1.0), &mut out);
        assert!(v.units[0].on, "set twice: still on");
        v.apply(on, Trigger::Set(0.0), &mut out);
        assert!(!v.units[0].on);
        let assign = Action::FxAssign {
            channel: 1,
            unit: 1,
        };
        v.apply(assign, Trigger::Set(1.0), &mut out);
        v.apply(assign, Trigger::Set(1.0), &mut out);
        assert!(v.units[1].assign[1]);
        let slot = Action::FxButton { unit: 0, button: 2 };
        v.apply(slot, Trigger::Set(1.0), &mut out);
        v.apply(slot, Trigger::Set(1.0), &mut out);
        assert!(v.units[0].slot_on[2]);
    }

    #[test]
    fn buttons_toggle_on_press() {
        let mut v = FxView::new(48_000, KitLibrary::none());
        let mut out = Vec::new();
        v.apply(Action::FxOn { unit: 1 }, Trigger::Press, &mut out);
        v.apply(Action::FxOn { unit: 1 }, Trigger::Release, &mut out);
        v.apply(
            Action::FxAssign {
                channel: 2,
                unit: 0,
            },
            Trigger::Press,
            &mut out,
        );
        v.apply(
            Action::FxButton { unit: 0, button: 1 },
            Trigger::Press,
            &mut out,
        );
        assert_eq!(
            fx(&out),
            [
                "SetOn(1, true)",
                "Assign { channel: 2, unit: 0, on: true }",
                "SetSlotOn(0, 1, true)"
            ]
        );
    }

    #[test]
    fn knobs_follow_the_unit_mode() {
        let mut v = FxView::new(48_000, KitLibrary::none());
        let mut out = Vec::new();
        v.apply(
            Action::FxKnob { unit: 0, knob: 2 },
            Trigger::Set(0.75),
            &mut out,
        );
        v.units[0].mode = FxMode::Single;
        v.apply(
            Action::FxKnob { unit: 0, knob: 2 },
            Trigger::Set(0.25),
            &mut out,
        );
        v.apply(
            Action::FxDryWet { unit: 0 },
            Trigger::Delta(-32.0),
            &mut out,
        );
        assert_eq!(
            fx(&out),
            [
                "SetAmount(0, 2, 0.75)",
                "SetParam(0, 2, 0.25)",
                "SetDryWet(0, 0.5)"
            ]
        );
    }

    #[test]
    fn out_of_range_units_are_ignored() {
        let mut v = FxView::new(48_000, KitLibrary::none());
        let mut out = Vec::new();
        assert!(!v.apply(Action::FxOn { unit: FX_UNITS }, Trigger::Press, &mut out));
        assert!(!v.apply(Action::Crossfader, Trigger::Set(0.5), &mut out));
    }

    #[test]
    fn all_commands_restore_units() {
        let mut v = FxView::new(48_000, KitLibrary::none());
        let all = fx(&v.all_commands());
        for u in 0..FX_UNITS {
            assert!(all.contains(&format!("SetOn({u}, false)")));
            assert!(all.contains(&format!("SetMode({u}, Group)")));
        }
    }

    #[test]
    fn switching_recalls_the_snapshot_when_enabled() {
        for restore in [false, true] {
            let mut v = FxView::new(48_000, KitLibrary::none());
            v.restore = restore;
            let mut out = Vec::new();
            v.units[0].amounts[0] = 0.8;
            v.units[0].slot_on[0] = true;
            v.store_snapshot(0);
            v.change_effect(0, Some(0), EffectKind::Gater, &mut out);
            v.change_effect(0, Some(0), EffectKind::Delay, &mut out);
            let expected = if restore { 0.8 } else { 0.0 };
            assert!(
                (v.units[0].amounts[0] - expected).abs() < 1e-6,
                "restore {restore}"
            );
            assert!(v.units[0].slot_on[0], "ON as it was or as kept");
        }
    }

    #[test]
    fn held_fx_assign_follows_the_controller() {
        let mut v = FxView::new(48_000, KitLibrary::none());
        let mut out = Vec::new();
        let held = Action::FxAssignHeld {
            channel: 2,
            unit: 1,
        };
        v.apply(held, Trigger::Press, &mut out);
        assert!(v.units[1].assign[2]);
        out.clear();
        v.apply(held, Trigger::Press, &mut out);
        assert!(
            v.units[1].assign[2] && out.is_empty(),
            "already on: nothing sent"
        );
        v.apply(held, Trigger::Release, &mut out);
        assert!(!v.units[1].assign[2]);
    }

    #[test]
    fn effect_select_steps_through_the_selection_and_wraps() {
        let mut v = FxView::new(48_000, KitLibrary::none());
        v.selection = vec![EffectKind::Delay, EffectKind::Reverb];
        let mut out = Vec::new();
        v.set_mode(2, FxMode::Group, &mut out);
        let select = Action::FxSelect { unit: 2, slot: 1 };
        v.apply(select, Trigger::Delta(1.0), &mut out);
        assert_eq!(v.units[2].kinds[1], EffectKind::Delay);
        v.apply(select, Trigger::Delta(2.0), &mut out);
        assert_eq!(v.units[2].kinds[1], EffectKind::None, "wraps round");
        v.apply(select, Trigger::Delta(-1.0), &mut out);
        assert_eq!(v.units[2].kinds[1], EffectKind::Reverb);
        v.set_mode(3, FxMode::Single, &mut out);
        v.apply(
            Action::FxSelect { unit: 3, slot: 0 },
            Trigger::Set(0.5),
            &mut out,
        );
        assert_eq!(v.units[3].kinds[0], EffectKind::Delay);
        v.apply(
            Action::FxSelect { unit: 3, slot: 1 },
            Trigger::Delta(1.0),
            &mut out,
        );
        assert_eq!(v.units[3].kinds[1], EffectKind::None, "Single has one");
    }

    #[test]
    fn snapshots_are_per_effect_and_rst_recalls_them() {
        let mut v = FxView::new(48_000, KitLibrary::none());
        let mut out = Vec::new();
        v.set_mode(1, FxMode::Single, &mut out);
        v.change_effect(1, None, EffectKind::Flanger, &mut out);
        v.units[1].params = [0.1, 0.2, 0.3];
        v.units[1].buttons = [false, true, false];
        v.units[1].dry_wet = 0.4;
        v.store_snapshot(1);
        v.set_mode(2, FxMode::Single, &mut out);
        v.change_effect(2, None, EffectKind::Flanger, &mut out);
        v.load_snapshot(2, &mut out);
        assert_eq!(v.units[2].params, [0.1, 0.2, 0.3]);
        assert_eq!(v.units[2].buttons, [false, true, false]);
        assert!((v.units[2].dry_wet - 0.4).abs() < 1e-6);
        let knob = |knob| Action::FxKnob { unit: 2, knob };
        v.apply(knob(1), Trigger::Set(0.8), &mut out);
        v.apply(knob(1), Trigger::Reset, &mut out);
        v.apply(Action::FxDryWet { unit: 2 }, Trigger::Set(1.0), &mut out);
        v.apply(Action::FxDryWet { unit: 2 }, Trigger::Reset, &mut out);
        assert!((v.units[2].params[1] - 0.2).abs() < 1e-6);
        assert!((v.units[2].dry_wet - 0.4).abs() < 1e-6);
        v.apply(Action::FxDryWet { unit: 3 }, Trigger::Set(1.0), &mut out);
        v.apply(Action::FxDryWet { unit: 3 }, Trigger::Reset, &mut out);
        assert_eq!(v.units[3].dry_wet, 0.0);
        v.units[1].params = [0.9; 3];
        out.clear();
        v.apply(
            Action::FxButton { unit: 1, button: 0 },
            Trigger::Press,
            &mut out,
        );
        assert_eq!(v.units[1].params, [0.1, 0.2, 0.3]);
        assert!(!v.units[1].buttons[0], "RST does not latch");
        v.change_effect(1, None, EffectKind::Reverb, &mut out);
        v.units[1].params = [0.9; 3];
        v.load_snapshot(1, &mut out);
        assert_eq!(v.units[1].params, EffectKind::Reverb.info().defaults);
        v.change_effect(1, None, EffectKind::ReverseDelay, &mut out);
        v.apply(
            Action::FxButton { unit: 1, button: 0 },
            Trigger::Press,
            &mut out,
        );
        assert!(v.units[1].buttons[0]);
    }

    #[test]
    fn routing_and_modes_are_sent_once_and_name_the_return() {
        let mut v = FxView::new(48_000, KitLibrary::none());
        let mut out = Vec::new();
        v.set_routing(2, FxRouting::Send, &mut out);
        v.set_routing(2, FxRouting::Send, &mut out);
        v.set_mode(3, FxMode::Single, &mut out);
        assert_eq!(fx(&out), ["SetRouting(2, Send)", "SetMode(3, Single)"]);
        assert_eq!(v.dry_wet_label(2), "RET");
        assert_eq!(v.dry_wet_label(0), "D/W");
        assert_eq!(v.modes()[3], FxMode::Single);
        v.set_mode(1, FxMode::DrumMachine, &mut out);
        assert_eq!(v.dry_wet_label(1), "VOL");
    }

    fn found(selection: &[EffectKind], query: &str) -> Vec<EffectKind> {
        let entries = effect_entries(selection, EffectKind::None);
        crate::search_combo::visible(&entries, query)
            .into_iter()
            .filter_map(|i| match &entries[i] {
                Entry::Item { value, .. } => Some(*value),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn effect_search_ignores_case_and_keeps_the_order() {
        let selection = [EffectKind::Reverb, EffectKind::Delay, EffectKind::Gater];
        assert_eq!(found(&selection, "").len(), 4, "none plus all");
        assert_eq!(
            found(&selection, " E"),
            [EffectKind::Reverb, EffectKind::Delay, EffectKind::Gater]
        );
        assert_eq!(found(&selection, "del"), [EffectKind::Delay]);
        assert_eq!(found(&selection, "zzz"), []);
        assert_eq!(found(&selection, "no"), [], "none only while idle");
    }

    #[test]
    fn the_current_effect_is_marked() {
        let entries = effect_entries(&[EffectKind::Delay], EffectKind::Delay);
        let marked: Vec<_> = entries
            .iter()
            .filter_map(|e| match e {
                Entry::Item {
                    value, selected, ..
                } => selected.then_some(*value),
                _ => None,
            })
            .collect();
        assert_eq!(marked, [EffectKind::Delay]);
    }

    #[test]
    fn beat_buttons_move_the_effects_time_knob() {
        let mut v = FxView::new(48_000, KitLibrary::none());
        v.selection = vec![EffectKind::Flanger, EffectKind::ReverseDelay];
        let mut out = Vec::new();
        let time = Action::FxTime { unit: 0 };
        v.set_mode(0, FxMode::Group, &mut out);
        assert!(v.apply(time, Trigger::Delta(8.0), &mut out));
        v.set_mode(0, FxMode::Single, &mut out);
        v.apply(
            Action::FxSelect { unit: 0, slot: 0 },
            Trigger::Delta(1.0),
            &mut out,
        );
        assert_eq!(v.units[0].kinds[0], EffectKind::Flanger);
        let rate = v.units[0].params[2];
        v.apply(time, Trigger::Delta(8.0), &mut out);
        assert!(
            (v.units[0].params[2] - (rate + 0.125).min(1.0)).abs() < 1e-6,
            "RATE"
        );
        v.apply(
            Action::FxSelect { unit: 0, slot: 0 },
            Trigger::Delta(1.0),
            &mut out,
        );
        assert_eq!(v.units[0].kinds[0], EffectKind::ReverseDelay);
        let beat = v.units[0].params[0];
        v.apply(time, Trigger::Delta(-8.0), &mut out);
        assert!(
            (v.units[0].params[0] - (beat - 0.125).max(0.0)).abs() < 1e-6,
            "BEAT"
        );
    }

    /// Each kind of command the FX units send: the view that sent it and a
    /// fresh view that reflects it end equal, and reflecting sends nothing.
    #[test]
    fn a_view_that_reflects_a_command_ends_as_the_one_that_sent_it() {
        type Move = Box<dyn Fn(&mut FxView, &mut Vec<Command>)>;
        let set = |v: f32| Trigger::Set(v);
        let press = Trigger::Press;
        let moves: Vec<(&str, Move)> = vec![
            (
                "on",
                Box::new(move |v, o| {
                    v.apply(Action::FxOn { unit: 0 }, set(1.0), o);
                }),
            ),
            (
                "dry/wet",
                Box::new(move |v, o| {
                    v.apply(Action::FxDryWet { unit: 1 }, set(0.4), o);
                }),
            ),
            (
                "amount",
                Box::new(move |v, o| {
                    v.apply(Action::FxKnob { unit: 0, knob: 2 }, set(0.7), o);
                }),
            ),
            (
                "slot on",
                Box::new(move |v, o| {
                    v.apply(Action::FxButton { unit: 1, button: 1 }, set(1.0), o);
                }),
            ),
            (
                "assign",
                Box::new(move |v, o| {
                    v.apply(
                        Action::FxAssign {
                            channel: 3,
                            unit: 0,
                        },
                        set(1.0),
                        o,
                    );
                }),
            ),
            (
                "effect",
                Box::new(move |v, o| {
                    v.apply(
                        Action::FxSelect { unit: 0, slot: 1 },
                        Trigger::Delta(2.0),
                        o,
                    );
                }),
            ),
            (
                "routing",
                Box::new(|v, o| v.set_routing(1, FxRouting::Send, o)),
            ),
            ("mode", Box::new(|v, o| v.set_mode(0, FxMode::Single, o))),
            (
                "single effect",
                Box::new(|v, o| {
                    v.set_mode(0, FxMode::Single, o);
                    v.apply(
                        Action::FxSelect { unit: 0, slot: 0 },
                        Trigger::Delta(3.0),
                        o,
                    );
                }),
            ),
            (
                "param",
                Box::new(move |v, o| {
                    v.set_mode(1, FxMode::Single, o);
                    v.apply(Action::FxKnob { unit: 1, knob: 1 }, set(0.6), o);
                }),
            ),
            (
                "button",
                Box::new(move |v, o| {
                    v.set_mode(1, FxMode::Single, o);
                    v.apply(Action::FxButton { unit: 1, button: 2 }, press, o);
                }),
            ),
        ];
        for (name, send) in moves {
            let mut sender = FxView::new(48_000, KitLibrary::none());
            let mut out = Vec::new();
            send(&mut sender, &mut out);
            assert!(!out.is_empty(), "{name}: something is sent");
            let mut reflecting = FxView::new(48_000, KitLibrary::none());
            for c in &out {
                if let Command::Fx(f) = c {
                    reflecting.reflect(f);
                }
            }
            assert_eq!(reflecting.status(), sender.status(), "{name}");
            assert_eq!(reflecting.routing, sender.routing, "{name}");
        }
    }
}
