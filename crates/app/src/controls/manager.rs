use crate::toolkit::text;
use crate::toolkit::{Space, Type, Width};
use eframe::egui::{self, Button, RichText, Ui};
use fades_control::device::{self, Device, Kind};
use fades_control::modifier::Gate;
use fades_control::output::{self, OutMapping};
use fades_control::{
    Action, Input, InputEvent, Interaction, Learn, Mapping, MidiId, MidiKind, deck_letter,
};

use super::{Controls, KEYBOARD};
use crate::features::Features;
use crate::i18n::tr;
use crate::modal;
use crate::search_combo::{self, Entry};

mod commands;
mod editors;

use crate::select::select;
use editors::Mode;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Selected {
    Native(&'static str),
    Device(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Row {
    In(usize),
    Out(usize),
    Pending,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Pending {
    pub action: Action,
    pub output: bool,
    pub focus: bool,
}

#[derive(Default)]
pub(super) struct Manager {
    pub selected: Option<Selected>,
    pub row: Option<Row>,
    pub pending: Option<Pending>,
    pub ask: Option<modal::Ask<Confirm>>,
    pub name_draft: Option<(usize, String)>,
    pub focus_name: bool,
    pub table_draft: Option<(usize, String)>,
    pub focus_table_name: bool,
    /// The MIDI ports the page offers, listed again every `PORT_LIST`.
    pub ports: PortLists,
    /// The features on: "Add In…" and "Add Out…" offer only their commands.
    offered: Features,
}

/// How often the page lists the MIDI ports again: listing them every frame
/// would stall the UI while a device is plugged in or out.
const PORT_LIST: std::time::Duration = std::time::Duration::from_secs(2);

/// The MIDI inputs and outputs, as last listed.
#[derive(Default)]
pub(super) struct PortLists {
    listed: Option<(std::time::Instant, Vec<String>, Vec<String>)>,
}

impl PortLists {
    /// The ports, listed with `list` when the last listing is `PORT_LIST` old.
    fn get(
        &mut self,
        now: std::time::Instant,
        list: impl FnOnce() -> (Vec<String>, Vec<String>),
    ) -> (Vec<String>, Vec<String>) {
        let fresh = self
            .listed
            .as_ref()
            .is_some_and(|(at, ..)| now.saturating_duration_since(*at) < PORT_LIST);
        if !fresh {
            let (inputs, outputs) = list();
            self.listed = Some((now, inputs, outputs));
        }
        self.listed
            .as_ref()
            .map_or_default(|(_, i, o)| (i.clone(), o.clone()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Confirm {
    RemoveDevice(usize),
    RemoveNative(&'static str),
    DeleteTable(usize),
}

const COLUMNS: [&str; 8] = [
    "Control",
    "I/O",
    "Assignment",
    "Mode",
    "Mapped to",
    "Cond1",
    "Cond2",
    "Comment",
];

const TABLE_HEIGHT: f32 = 220.0;

pub(super) fn bare_name(action: Action) -> String {
    let label = action.label();
    for prefix in ["Deck ", "Ch "] {
        if let Some(rest) = label.strip_prefix(prefix)
            && rest.len() > 2
            && rest.as_bytes()[1] == b' '
        {
            return rest[2..].to_owned();
        }
    }
    if let Some(rest) = label.strip_prefix("FX")
        && rest.len() > 2
        && rest.as_bytes()[0].is_ascii_digit()
        && rest.as_bytes()[1] == b' '
    {
        return rest[2..].to_owned();
    }
    label
}

pub(super) fn assignment_label(mut action: Action, focus: bool) -> String {
    if focus && action.has_deck() {
        return "Device Target".to_owned();
    }
    if action.has_deck() {
        let mut copy = action;
        let deck = copy
            .deck_mut()
            .map(|d| *d)
            .or_else(|| action.channel_mut().map(|c| *c));
        return format!("Deck {}", deck_letter(deck.unwrap_or(0)));
    }
    if let Some(unit) = action.unit_mut() {
        return format!("FX Unit {}", *unit + 1);
    }
    "Global".to_owned()
}

fn condition_cells(gate: &Gate) -> [String; 2] {
    let mut cells = gate
        .conditions
        .iter()
        .map(|c| format!("M{}={}", c.modifier + 1, c.value))
        .chain(gate.states.iter().map(|s| {
            let channel = match (s.channel, s.control.on_unit()) {
                (None, _) => "Focus".to_owned(),
                (Some(u), true) => format!("FX {}", u + 1),
                (Some(d), false) => deck_letter(d).to_string(),
            };
            format!("{channel}.{}={}", s.control.label(), s.value)
        }));
    [
        cells.next().unwrap_or_default(),
        cells.next().unwrap_or_default(),
    ]
}

pub(super) fn in_cells(m: &Mapping) -> [String; 8] {
    let [c1, c2] = condition_cells(&m.gate);
    [
        bare_name(m.action),
        "In".to_owned(),
        assignment_label(m.action, m.focus),
        Mode::of(m).label().to_owned(),
        m.input.to_string(),
        c1,
        c2,
        m.comment.clone(),
    ]
}

pub(super) fn out_cells(o: &OutMapping) -> [String; 8] {
    let gate = Gate {
        conditions: o.conditions.clone(),
        states: o.states.clone(),
        value: None,
    };
    let [c1, c2] = condition_cells(&gate);
    [
        bare_name(o.action),
        "Out".to_owned(),
        assignment_label(o.action, o.focus),
        "Output".to_owned(),
        o.output.to_string(),
        c1,
        c2,
        o.comment.clone(),
    ]
}

pub(super) fn is_factory(m: &Mapping, defaults: &[Mapping]) -> bool {
    defaults.iter().any(|d| {
        d.input == m.input
            && d.action == m.action
            && d.interaction == m.interaction
            && d.gate == m.gate
            && d.invert == m.invert
            && d.focus == m.focus
    })
}

fn pending_cells(p: &Pending) -> [String; 8] {
    [
        bare_name(p.action),
        if p.output { "Out" } else { "In" }.to_owned(),
        assignment_label(p.action, p.focus),
        if p.output { "Output" } else { "—" }.to_owned(),
        "—".to_owned(),
        String::new(),
        String::new(),
        String::new(),
    ]
}

fn is_button(input: &Input) -> bool {
    !matches!(
        input,
        Input::Midi {
            kind: MidiKind::Cc | MidiKind::PitchBend,
            ..
        } | Input::MidiPair { .. }
    )
}

pub(super) fn source_of(device: Option<&Device>, native: Option<&str>, source: &str) -> bool {
    match (device, native) {
        (Some(d), _) => match (d.kind, d.in_port.as_deref()) {
            (Kind::Keyboard, _) => source == KEYBOARD,
            (Kind::Midi, Some(port)) => source == port,
            (Kind::Midi, None) => source != KEYBOARD,
        },
        (None, Some(native)) => source == native,
        (None, None) => false,
    }
}

impl Controls {
    fn selected_device(&self) -> Option<(usize, &Device)> {
        match self.manager.selected {
            Some(Selected::Device(i)) => self.set.devices.get(i).map(|d| (i, d)),
            _ => None,
        }
    }

    /// The features whose commands the page offers to map.
    pub fn offer(&mut self, features: &Features) {
        self.manager.offered.clone_from(features);
    }

    pub fn selected_native(&mut self) -> Option<&'static str> {
        self.fix_selection();
        match self.manager.selected {
            Some(Selected::Native(name)) => Some(name),
            _ => None,
        }
    }

    fn selected_native_source(&self) -> Option<&'static str> {
        match self.manager.selected {
            Some(Selected::Native(name)) => self
                .devices
                .iter()
                .find(|d| d.name() == name)
                .map(|d| d.source()),
            _ => None,
        }
    }

    pub(super) fn rows(&self) -> Vec<(Row, [String; 8], bool)> {
        let mut rows = Vec::new();
        match self.manager.selected {
            Some(Selected::Native(name)) => {
                let device = self.devices.iter().find(|d| d.name() == name);
                let defaults = device.map_or_default(|d| d.default_mappings());
                for (i, m) in self.set.mappings.iter().enumerate() {
                    let own = match &m.native {
                        Some(native) => native == name,
                        None => device.is_some_and(|d| d.owns_input(&m.input)),
                    };
                    if own {
                        rows.push((Row::In(i), in_cells(m), is_factory(m, &defaults)));
                    }
                }
            }
            Some(Selected::Device(d)) => {
                if let Some(device) = self.set.devices.get(d) {
                    for (i, m) in self.set.mappings.iter().enumerate() {
                        if device.owns(m) {
                            rows.push((Row::In(i), in_cells(m), false));
                        }
                    }
                    for (i, o) in self.set.outputs.iter().enumerate() {
                        if device.owns_output(o) {
                            rows.push((Row::Out(i), out_cells(o), false));
                        }
                    }
                }
            }
            None => {}
        }
        if let Some(p) = &self.manager.pending {
            rows.push((Row::Pending, pending_cells(p), false));
        }
        rows
    }

    fn fix_selection(&mut self) {
        let valid = match self.manager.selected {
            Some(Selected::Native(name)) => {
                self.is_listed_native(name) && self.devices.iter().any(|d| d.name() == name)
            }
            Some(Selected::Device(i)) => i < self.set.devices.len(),
            None => false,
        };
        if !valid {
            self.manager.selected = self.list_rows().into_iter().next().map(|r| r.pick);
            self.manager.row = None;
            self.manager.pending = None;
            self.learn = None;
        }
        let row_valid = match self.manager.row {
            Some(Row::In(i)) => i < self.set.mappings.len(),
            Some(Row::Out(i)) => i < self.set.outputs.len(),
            Some(Row::Pending) => self.manager.pending.is_some(),
            None => true,
        };
        if !row_valid {
            self.manager.row = None;
            self.learn = None;
        }
    }

    pub(super) fn select(&mut self, selected: Selected) {
        if self.manager.selected.as_ref() != Some(&selected) {
            self.manager.selected = Some(selected);
            self.manager.row = None;
            self.manager.pending = None;
            self.manager.name_draft = None;
            self.manager.table_draft = None;
            self.learn = None;
            self.message = None;
        }
    }

    /// The Controllers page: the list of controllers, and under it the one
    /// chosen: its settings, ports, mappings and configuration file.
    /// `native` draws a native controller's own settings.
    pub fn contents(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        native: &mut dyn FnMut(&mut Ui, &mut Controls, &'static str),
    ) {
        self.sync_tables();
        self.fix_selection();
        self.controller_list(ui, ctx);
        ui.add_space(Space::L);
        ui.separator();
        if self.manager.selected.is_some() {
            self.editor(ui, ctx, native);
        } else {
            text::note(ui, tr("Choose a controller in the list, or add one."));
        }
        if let Some(message) = &self.message {
            text::note(ui, message.as_str());
        }
        match modal::show(ctx, &mut self.manager.ask) {
            Some(Confirm::RemoveDevice(i)) => self.remove_device(i),
            Some(Confirm::RemoveNative(name)) => self.remove_native(name),
            Some(Confirm::DeleteTable(i)) => self.delete_table(i),
            None => {}
        }
    }

    /// The controller chosen in the list.
    fn editor(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        native: &mut dyn FnMut(&mut Ui, &mut Controls, &'static str),
    ) {
        let Some(row) = self
            .list_rows()
            .into_iter()
            .find(|r| self.manager.selected.as_ref() == Some(&r.pick))
        else {
            return;
        };
        ui.horizontal(|ui| {
            ui.label(RichText::new(&row.name).size(Type::TITLE).strong());
            crate::toolkit::text::caption(ui, &row.kind.label().to_uppercase());
        });
        ui.add_space(Space::S);
        text::heading(ui, &tr("Settings").to_uppercase());
        match self.manager.selected {
            Some(Selected::Native(name)) => native(ui, self, name),
            Some(Selected::Device(i)) => {
                self.name_row(ui, i);
                self.comment_row(ui, i);
                self.target_row(ui, i);
                if self.set.devices[i].kind == Kind::Midi {
                    ui.add_space(Space::M);
                    text::heading(ui, &tr("Ports").to_uppercase());
                    self.port_row(ui, i, ctx);
                }
            }
            None => {}
        }
        ui.add_space(Space::M);
        text::heading(ui, &tr("Mapping").to_uppercase());
        self.mapping_row(ui);
        self.modifier_state(ui);
        ui.add_space(Space::S);
        self.assignment_table(ui);
        ui.add_space(Space::S);
        self.device_mapping(ui);
        ui.add_space(Space::S);
        self.mapping_details(ui);
        ui.add_space(Space::M);
        text::heading(ui, &tr("Configuration").to_uppercase());
        ui.horizontal(|ui| {
            if ui
                .button(tr("Import…"))
                .on_hover_text(tr(
                    "Reads a controller file of this app (settings and mapping), or adds a mapping from a .fmap (or .bsmap) or .tsi file (only read)",
                ))
                .clicked()
            {
                self.import_config();
            }
            if ui
                .button(tr("Export…"))
                .on_hover_text(tr(
                    "Saves this controller's settings and mapping to a file, to use them on another computer",
                ))
                .clicked()
            {
                self.export_config();
            }
        });
    }

    fn name_row(&mut self, ui: &mut Ui, i: usize) {
        let names = self.profile_names();
        let (stock, name) = {
            let d = &self.set.devices[i];
            (d.is_default(&names), d.name.clone())
        };
        ui.horizontal(|ui| {
            ui.label(tr("Name"));
            if stock {
                ui.label(name).on_hover_text(tr(
                    "A stock device keeps its name; its mappings are in Mapping below",
                ));
                return;
            }
            if self
                .manager
                .name_draft
                .as_ref()
                .is_none_or(|(d, _)| *d != i)
            {
                self.manager.name_draft = Some((i, name));
            }
            let Some((_, draft)) = &mut self.manager.name_draft else {
                return;
            };
            let field = ui.add(egui::TextEdit::singleline(draft).desired_width(Width::LONG));
            if std::mem::take(&mut self.manager.focus_name) {
                field.request_focus();
            }
            if field.lost_focus() {
                let draft = draft.clone();
                if self.set.devices[i].rename(&draft, &names) {
                    self.save();
                } else if draft.trim() != self.set.devices[i].name {
                    self.message = Some(format!(
                        "\"{}\" cannot be used: the name is empty or a stock model's",
                        draft.trim()
                    ));
                }
                self.manager.name_draft = None;
            }
        });
    }

    pub(super) fn duplicate_device(&mut self, i: usize) {
        if let Some(copy) = self.set.duplicate_device(i) {
            self.set.copy_tables(i, copy);
            self.select(Selected::Device(copy));
            self.save();
        }
    }

    fn comment_row(&mut self, ui: &mut Ui, i: usize) {
        ui.horizontal(|ui| {
            ui.label(tr("Comment"));
            let comment = &mut self.set.devices[i].comment;
            let field = ui
                .add(egui::TextEdit::singleline(comment).desired_width(Width::LONG))
                .on_hover_text(tr("Shown after the name, to tell two units apart"));
            if field.lost_focus() {
                self.save();
            }
        });
    }

    fn port_row(&mut self, ui: &mut Ui, i: usize, ctx: &egui::Context) {
        let (in_port, out_port) = {
            let d = &self.set.devices[i];
            (d.in_port.clone(), d.out_port.clone())
        };
        let mut new_in = None;
        let mut new_out = None;
        let mut ports = std::mem::take(&mut self.manager.ports);
        let (inputs, outputs) = ports.get(std::time::Instant::now(), || {
            (self.input_ports(), self.output_ports())
        });
        self.manager.ports = ports;
        ui.horizontal(|ui| {
            ui.label(tr("In-Port"));
            new_in = port_combo(ui, "cm-in-port", in_port.as_deref(), "All Ports", inputs)
                .map(PortChoice::port);
            ui.label(tr("Out-Port"));
            new_out = port_combo(ui, "cm-out-port", out_port.as_deref(), "None", outputs)
                .map(PortChoice::port);
        });
        if let Some(port) = new_in
            && self.move_in_port(i, port.as_deref())
        {
            if let Some(new) = &port
                && !self.ports.iter().any(|p| p.name == *new)
            {
                self.connect(new, ctx);
            }
            self.save();
        }
        if let Some(port) = new_out
            && self.move_out_port(i, port.as_deref())
        {
            if let Some(new) = &port
                && !self.leds.iter().any(|l| l.port.name == *new)
            {
                self.connect_output(new);
            }
            self.resend_leds();
            self.save();
        }
    }

    /// Moves a MIDI controller to another In-Port, closing the old one when
    /// no controller listens there any more. Whether it changed.
    pub(super) fn move_in_port(&mut self, i: usize, port: Option<&str>) -> bool {
        let port = port.map(str::to_owned);
        let Some(old) = self.set.devices.get(i).map(|d| d.in_port.clone()) else {
            return false;
        };
        if old == port {
            return false;
        }
        self.set.set_in_port(i, port.clone());
        if let Some(old) = &old {
            self.release_in(old);
        }
        if let Some(new) = &port
            && !self.set.midi_inputs.contains(new)
        {
            self.set.midi_inputs.push(new.clone());
        }
        true
    }

    /// Moves a MIDI controller to another Out-Port, closing the old one
    /// when no controller answers there any more. Whether it changed.
    pub(super) fn move_out_port(&mut self, i: usize, port: Option<&str>) -> bool {
        let port = port.map(str::to_owned);
        let Some(old) = self.set.devices.get(i).map(|d| d.out_port.clone()) else {
            return false;
        };
        if old == port {
            return false;
        }
        self.set.set_out_port(i, port.clone());
        if let Some(old) = &old {
            self.release_out(old);
        }
        if let Some(new) = &port
            && !self.set.midi_outputs.contains(new)
        {
            self.set.midi_outputs.push(new.clone());
        }
        true
    }

    fn target_row(&mut self, ui: &mut Ui, i: usize) {
        let label = |t: device::Target| match t {
            None => "Focus".to_owned(),
            Some(d) => format!("Deck {}", deck_letter(d)),
        };
        let mut target = self.set.devices[i].target;
        let before = target;
        ui.horizontal(|ui| {
            ui.label(tr("Device Target"));
            select("cm-target", label(target))
                .options(
                    ui,
                    &mut target,
                    std::iter::once(None)
                        .chain((0..fades_engine::DECKS).map(Some))
                        .map(|t| (t, label(t))),
                )
                .on_hover_text(tr(
                    "The deck of the mappings assigned to Device Target: the one with the focus, or a fixed deck",
                ));
        });
        if target != before {
            self.set.devices[i].target = target;
            self.resend_leds();
            self.save();
        }
    }

    fn modifier_state(&self, ui: &mut Ui) {
        let source = match self.manager.selected {
            Some(Selected::Device(i)) => {
                match (self.set.devices[i].kind, &self.set.devices[i].in_port) {
                    (Kind::Keyboard, _) => Some(KEYBOARD.to_owned()),
                    (Kind::Midi, Some(p)) => Some(p.clone()),
                    (Kind::Midi, None) => None,
                }
            }
            _ => None,
        };
        let values = source
            .and_then(|s| self.sources.get(&s))
            .map(|s| s.modifiers.0);
        ui.horizontal(|ui| {
            ui.label(tr("Modifier State"));
            match values {
                Some(values) => {
                    for (i, v) in values.iter().enumerate() {
                        ui.label(RichText::new(format!("M{}={v}", i + 1)).monospace());
                    }
                }
                None => {
                    text::note(ui, "—");
                }
            }
        });
    }

    fn assignment_table(&mut self, ui: &mut Ui) {
        text::heading(ui, &tr("Assignment Table").to_uppercase());
        let rows = self.rows();
        let mut clicked = None;
        let height = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
        let mut builder = egui_extras::TableBuilder::new(ui)
            .id_salt("cm-table")
            .striped(true)
            .resizable(true)
            .sense(egui::Sense::click())
            .max_scroll_height(TABLE_HEIGHT)
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center));
        for i in 0..COLUMNS.len() {
            builder = builder.column(if i + 1 == COLUMNS.len() {
                egui_extras::Column::remainder().at_least(60.0).clip(true)
            } else {
                egui_extras::Column::auto().at_least(40.0).clip(true)
            });
        }
        builder
            .header(20.0, |mut header| {
                for column in COLUMNS {
                    header.col(|ui| {
                        ui.label(RichText::new(tr(column)).strong().small());
                    });
                }
            })
            .body(|body| {
                body.rows(height, rows.len(), |mut row| {
                    let (id, cells, factory) = &rows[row.index()];
                    row.set_selected(self.manager.row == Some(*id));
                    for cell in cells {
                        row.col(|ui| {
                            let text = RichText::new(cell.as_str());
                            ui.add(
                                egui::Label::new(if *factory { text.weak() } else { text })
                                    .selectable(false)
                                    .truncate(),
                            );
                        });
                    }
                    if row.response().clicked() {
                        clicked = Some(*id);
                    }
                });
            });
        if let Some(row) = clicked {
            self.manager.row = Some(row);
            self.learn = None;
        }
        let mut add = None;
        let mut delete = false;
        let mut duplicate = false;
        ui.horizontal(|ui| {
            let editable = self.manager.selected.is_some();
            let offered = self.manager.offered.clone();
            ui.add_enabled_ui(editable, |ui| {
                if let Some(action) = commands::menu(ui, "Add In…", |a| offered.allows(&a)) {
                    add = Some((action, false));
                }
                let midi = self
                    .selected_device()
                    .is_some_and(|(_, d)| d.kind == Kind::Midi);
                ui.add_enabled_ui(midi, |ui| {
                    if let Some(action) = commands::menu(ui, "Add Out…", |a| {
                        offered.allows(&a) && output::supported(a)
                    }) {
                        add = Some((action, true));
                    }
                });
            });
            let has_row = self.manager.row.is_some();
            if ui.add_enabled(has_row, Button::new(tr("Delete"))).clicked() {
                delete = true;
            }
            let dup = matches!(self.manager.row, Some(Row::In(_) | Row::Out(_)));
            if ui.add_enabled(dup, Button::new(tr("Duplicate"))).clicked() {
                duplicate = true;
            }
        });
        if let Some((action, output)) = add {
            self.manager.pending = Some(Pending {
                action,
                output,
                focus: action.has_deck(),
            });
            self.manager.row = Some(Row::Pending);
            self.learn = None;
        }
        if delete {
            self.delete_row();
        }
        if duplicate {
            self.duplicate_row();
        }
    }

    fn delete_row(&mut self) {
        if matches!(self.manager.row, Some(Row::In(_) | Row::Out(_))) {
            self.fork_table();
        }
        match self.manager.row.take() {
            Some(Row::In(i)) if i < self.set.mappings.len() => {
                self.set.mappings.remove(i);
                self.save();
            }
            Some(Row::Out(i)) if i < self.set.outputs.len() => {
                self.set.outputs.remove(i);
                self.resend_leds();
                self.save();
            }
            Some(Row::Pending) => self.manager.pending = None,
            _ => {}
        }
        self.learn = None;
    }

    fn duplicate_row(&mut self) {
        if matches!(self.manager.row, Some(Row::In(_) | Row::Out(_))) {
            self.fork_table();
        }
        match self.manager.row {
            Some(Row::In(i)) if i < self.set.mappings.len() => {
                let copy = self.set.mappings[i].clone();
                self.set.mappings.push(copy);
                self.manager.row = Some(Row::In(self.set.mappings.len() - 1));
                self.save();
            }
            Some(Row::Out(i)) if i < self.set.outputs.len() => {
                let copy = self.set.outputs[i].clone();
                self.set.outputs.push(copy);
                self.manager.row = Some(Row::Out(self.set.outputs.len() - 1));
                self.resend_leds();
                self.save();
            }
            _ => {}
        }
    }

    fn row_action(&self) -> Option<(Action, bool)> {
        match self.manager.row? {
            Row::In(i) => self.set.mappings.get(i).map(|m| (m.action, false)),
            Row::Out(i) => self.set.outputs.get(i).map(|o| (o.action, true)),
            Row::Pending => self.manager.pending.as_ref().map(|p| (p.action, p.output)),
        }
    }

    fn device_mapping(&mut self, ui: &mut Ui) {
        text::heading(ui, &tr("Device Mapping").to_uppercase());
        let Some((action, output)) = self.row_action() else {
            text::note(ui, tr("Select a row, or add a command."));
            return;
        };
        let mut chosen = None;
        let mut reset = false;
        ui.horizontal(|ui| {
            let learning = self.learn.is_some();
            let label = if learning {
                tr("Waiting… (move a control)")
            } else {
                tr("Learn")
            };
            if ui.add(Button::new(label).selected(learning)).clicked() {
                self.learn = if learning {
                    None
                } else {
                    self.learn_output = output;
                    Some(Learn::new(action))
                };
            }
            ui.label(tr("Mapped to"));
            let current = match self.manager.row {
                Some(Row::In(i)) => self.set.mappings[i].input.to_string(),
                Some(Row::Out(i)) => self.set.outputs[i].output.to_string(),
                _ => "—".to_owned(),
            };
            match self.selected_device().map(|(_, d)| d.kind) {
                Some(Kind::Midi) => chosen = editors::midi_menu(ui, &current),
                Some(Kind::Keyboard) if !output => chosen = editors::key_menu(ui, &current),
                _ => {
                    ui.label(current);
                }
            }
            let has_control = matches!(self.manager.row, Some(Row::In(_) | Row::Out(_)));
            if ui
                .add_enabled(has_control, Button::new(tr("Reset")))
                .on_hover_text(tr("Forgets the control; the command waits for another"))
                .clicked()
            {
                reset = true;
            }
        });
        if let Some(input) = chosen {
            self.assign_input(input);
        }
        if reset {
            self.reset_row();
        }
        let comment: Option<&mut String> = match self.manager.row {
            Some(Row::In(i)) => self.set.mappings.get_mut(i).map(|m| &mut m.comment),
            Some(Row::Out(i)) => self.set.outputs.get_mut(i).map(|o| &mut o.comment),
            _ => None,
        };
        if let Some(comment) = comment {
            let mut changed = false;
            ui.horizontal(|ui| {
                ui.label(tr("Comment"));
                changed = ui.text_edit_singleline(comment).lost_focus();
            });
            if changed {
                self.fork_table();
                self.save();
            }
        }
        if let Some(Row::In(i)) = self.manager.row
            && matches!(self.manager.selected, Some(Selected::Native(_)))
            && let Some(m) = self.set.mappings.get_mut(i)
            && matches!(m.input, Input::Hid(_))
        {
            let changed = crate::widgets::check(ui, &mut m.override_factory, "Override factory map")
                .on_hover_text(tr(
                    "Only the table maps this control: its built-in function (SHIFT, deck layers, pad modes…) is skipped",
                ))
                .changed();
            if changed {
                self.save();
            }
        }
    }

    fn assign_input(&mut self, input: Input) {
        let learned = Mapping::new(input, Action::Crossfader, Interaction::Direct);
        self.take_learned(learned.input, None);
    }

    fn reset_row(&mut self) {
        if matches!(self.manager.row, Some(Row::In(_) | Row::Out(_))) {
            self.fork_table();
        }
        let pending = match self.manager.row {
            Some(Row::In(i)) if i < self.set.mappings.len() => {
                let m = self.set.mappings.remove(i);
                Some(Pending {
                    action: m.action,
                    output: false,
                    focus: m.focus,
                })
            }
            Some(Row::Out(i)) if i < self.set.outputs.len() => {
                let o = self.set.outputs.remove(i);
                self.resend_leds();
                Some(Pending {
                    action: o.action,
                    output: true,
                    focus: o.focus,
                })
            }
            _ => None,
        };
        if pending.is_some() {
            self.manager.pending = pending;
            self.manager.row = Some(Row::Pending);
            self.learn = None;
            self.save();
        }
    }

    fn take_learned(&mut self, input: Input, interaction: Option<Interaction>) {
        let device = self.selected_device().map(|(_, d)| d.clone());
        match self.manager.row {
            Some(Row::Pending) => {
                let Some(p) = self.manager.pending.take() else {
                    return;
                };
                if p.output {
                    let mut o = OutMapping::new(input, p.action);
                    o.focus = p.focus && p.action.has_deck();
                    o.port = device.as_ref().and_then(|d| d.out_port.clone());
                    o.device = device.as_ref().map(|d| d.id);
                    self.set.outputs.push(o);
                    self.manager.row = Some(Row::Out(self.set.outputs.len() - 1));
                    self.resend_leds();
                } else {
                    let interaction = interaction.unwrap_or_else(|| p.action.default_interaction());
                    let mut m = Mapping::new(input, p.action, interaction);
                    m.focus = p.focus && p.action.has_deck();
                    m.port = device
                        .as_ref()
                        .filter(|d| d.kind == Kind::Midi)
                        .and_then(|d| d.in_port.clone());
                    m.device = device.as_ref().map(|d| d.id);
                    if let Some(Selected::Native(name)) = self.manager.selected {
                        m.native = Some(name.to_owned());
                    }
                    self.set.mappings.push(m);
                    self.manager.row = Some(Row::In(self.set.mappings.len() - 1));
                }
            }
            Some(Row::In(i)) if i < self.set.mappings.len() => {
                let m = &mut self.set.mappings[i];
                if let Some(interaction) = interaction
                    && is_button(&m.input) != is_button(&input)
                {
                    m.interaction = interaction;
                }
                m.input = input;
            }
            Some(Row::Out(i)) if i < self.set.outputs.len() => {
                self.set.outputs[i].output = input;
                self.resend_leds();
            }
            _ => return,
        }
        self.learn = None;
        self.fork_table();
        self.save();
    }

    pub fn learn_from(&mut self, source: &str, event: &InputEvent) -> bool {
        let Some(mut learn) = self.learn else {
            return false;
        };
        let device = self.selected_device().map(|(_, d)| d);
        if !source_of(device, self.selected_native_source(), source) {
            return false;
        }
        let action = learn.action;
        if self.learn_output {
            let Some(o) = output::learn(action, event) else {
                return false;
            };
            self.message = Some(format!("Learned LED {} ← {}", o.output, bare_name(action)));
            self.take_learned(o.output, None);
            return true;
        }
        let Some(learned) = learn.accept(event) else {
            self.learn = Some(learn);
            return false;
        };
        self.message = Some(format!("Learned {} → {}", learned.input, action.label()));
        self.take_learned(learned.input, Some(learned.interaction));
        true
    }

    fn mapping_details(&mut self, ui: &mut Ui) {
        text::heading(ui, &tr("Mapping Details").to_uppercase());
        let changed = match self.manager.row {
            Some(Row::In(i)) if i < self.set.mappings.len() => {
                editors::in_details(ui, &mut self.set.mappings[i])
            }
            Some(Row::Out(i)) if i < self.set.outputs.len() => {
                editors::out_details(ui, &mut self.set.outputs[i])
            }
            Some(Row::Pending) => {
                if let Some(p) = &mut self.manager.pending {
                    editors::assignment(ui, &mut p.action, &mut p.focus);
                }
                false
            }
            _ => false,
        };
        if changed {
            if matches!(self.manager.row, Some(Row::Out(_))) {
                self.resend_leds();
            }
            self.fork_table();
            self.save();
        }
    }
}

#[derive(Clone)]
enum PortChoice {
    None,
    Port(String),
}

impl PortChoice {
    fn port(self) -> Option<String> {
        match self {
            Self::None => None,
            Self::Port(p) => Some(p),
        }
    }
}

fn port_combo(
    ui: &mut Ui,
    id: &str,
    current: Option<&str>,
    none: &str,
    mut ports: Vec<String>,
) -> Option<PortChoice> {
    let mut selected_text = current.unwrap_or(none).to_owned();
    if let Some(p) = current
        && !ports.iter().any(|q| q == p)
    {
        ports.push(p.to_owned());
        selected_text = format!("{p} ({})", tr("not connected"));
    }
    let mut entries = vec![Entry::item(PortChoice::None, none, current.is_none())];
    for p in ports {
        let on = current == Some(p.as_str());
        entries.push(Entry::item(PortChoice::Port(p.clone()), p, on));
    }
    search_combo::show(ui, id, selected_text, 200.0, &entries).1
}

pub(super) fn midi_input(channel: u8, kind: MidiKind, number: u8) -> Input {
    MidiId {
        channel,
        kind,
        number,
    }
    .input()
}

pub(super) fn hint(notes: &str, tested: bool) -> String {
    let untested =
        tr("Not tried with the real device yet: tell us how it goes with Report a Problem…");
    match (notes.is_empty(), tested) {
        (_, true) => notes.to_owned(),
        (true, false) => untested.to_owned(),
        (false, false) => format!("{notes}\n\n{untested}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_lists_the_ports_again_only_every_two_seconds() {
        let mut lists = PortLists::default();
        let mut listings = 0;
        let mut list = || {
            listings += 1;
            (vec![format!("in {listings}")], Vec::new())
        };
        let t0 = std::time::Instant::now();
        assert_eq!(lists.get(t0, &mut list).0, ["in 1"]);
        let soon = t0 + std::time::Duration::from_millis(500);
        assert_eq!(lists.get(soon, &mut list).0, ["in 1"], "every frame: kept");
        assert_eq!(lists.get(t0 + PORT_LIST, &mut list).0, ["in 2"]);
        assert_eq!(listings, 2);
    }

    #[test]
    fn untested_models_get_a_hint() {
        assert_eq!(hint("", true), "");
        assert_eq!(hint("No jogs.", true), "No jogs.");
        assert!(hint("", false).starts_with("Not tried with the real device yet"));
        assert!(hint("No jogs.", false).starts_with("No jogs.\n\nNot tried"));
        assert!(fades_control::profile::native_tested(
            fades_control::s4mk3::NAME
        ));
        assert!(!fades_control::profile::native_tested(
            fades_control::kontrol::s3::NAME
        ));
        assert!(fades_control::profile::all().iter().all(|p| !p.tested));
    }

    #[test]
    fn the_page_draws_with_a_row_chosen() {
        let mut c = Controls::detached();
        c.manager.selected = Some(Selected::Device(0));
        let ctx = egui::Context::default();
        for frame in 0..3 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    c.contents(ui, &ctx, &mut |_, _, _| {});
                });
            });
            out.textures_delta.clear();
            if frame == 0 {
                c.manager.row = Some(Row::In(0));
            }
        }
        assert_eq!(c.manager.row, Some(Row::In(0)));
        assert_eq!(c.set.tables.len(), 1, "the keyboard's table");
    }

    #[test]
    fn a_midi_controller_shows_its_settings_ports_and_configuration() {
        let mut c = Controls::detached();
        c.set
            .devices
            .push(Device::midi("Knobs", Some("K".into()), None));
        c.sync_tables();
        c.manager.selected = Some(Selected::Device(1));
        let ctx = egui::Context::default();
        let mut texts = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    c.contents(ui, &ctx, &mut |_, _, _| {});
                });
            });
            out.textures_delta.clear();
            texts = out
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                    _ => None,
                })
                .collect();
        }
        for part in [
            "SETTINGS",
            "PORTS",
            "MAPPING",
            "CONFIGURATION",
            "Remove",
            "Export…",
        ] {
            assert!(texts.iter().any(|t| t == part), "{part} in {texts:?}");
        }
        assert_eq!(c.manager.selected, Some(Selected::Device(1)));
    }

    #[test]
    fn without_a_native_controller_none_is_selected() {
        let mut c = Controls::detached();
        assert_eq!(c.selected_native(), None);
        c.manager.selected = Some(Selected::Native("Kontrol S4 MK3"));
        assert_eq!(c.selected_native(), None, "not present: dropped");
    }

    #[test]
    fn factory_rows_are_the_defaults_left_as_they_are() {
        let defaults = vec![Mapping::new(
            Input::Hid("Left.Cue".into()),
            Action::Cue { deck: 0 },
            Interaction::Hold,
        )];
        let mut m = defaults[0].clone();
        assert!(is_factory(&m, &defaults));
        m.override_factory = true;
        assert!(is_factory(&m, &defaults), "override alone changes nothing");
        m.comment = "mine".into();
        assert!(is_factory(&m, &defaults), "a comment neither");
        m.action = Action::Keylock { deck: 0 };
        assert!(!is_factory(&m, &defaults));
        let mut m = defaults[0].clone();
        m.focus = true;
        assert!(!is_factory(&m, &defaults), "edited assignment");
    }

    #[test]
    fn the_control_column_drops_the_deck_channel_and_unit() {
        assert_eq!(bare_name(Action::PlayPause { deck: 1 }), "Play/Pause");
        assert_eq!(bare_name(Action::Volume { channel: 2 }), "Volume");
        assert_eq!(bare_name(Action::FxKnob { unit: 0, knob: 2 }), "Knob 3");
        assert_eq!(bare_name(Action::Crossfader), Action::Crossfader.label());
    }

    #[test]
    fn the_assignment_column() {
        assert_eq!(
            assignment_label(Action::PlayPause { deck: 2 }, true),
            "Device Target"
        );
        assert_eq!(
            assignment_label(Action::PlayPause { deck: 2 }, false),
            "Deck C"
        );
        assert_eq!(
            assignment_label(Action::Volume { channel: 1 }, false),
            "Deck B"
        );
        assert_eq!(
            assignment_label(Action::FxOn { unit: 3 }, true),
            "FX Unit 4"
        );
        assert_eq!(assignment_label(Action::Crossfader, true), "Global");
    }

    #[test]
    fn rows_show_their_columns() {
        let mut m = Mapping::new(
            midi_input(0, MidiKind::Note, 60),
            Action::Cue { deck: 0 },
            Interaction::Hold,
        );
        m.gate.conditions.push(fades_control::modifier::Condition {
            modifier: 0,
            value: 1,
        });
        m.comment = "pad".into();
        assert_eq!(
            in_cells(&m),
            [
                "Cue",
                "In",
                "Deck A",
                "Hold",
                "Ch01 Note C3",
                "M1=1",
                "",
                "pad"
            ]
            .map(str::to_owned)
        );
        let mut o = OutMapping::new(
            midi_input(1, MidiKind::Cc, 7),
            Action::Volume { channel: 0 },
        );
        o.focus = true;
        o.states.push(fades_control::state::StateCondition {
            control: fades_control::state::Control::Playing,
            channel: Some(1),
            value: 1,
        });
        let cells = out_cells(&o);
        assert_eq!(
            &cells[..5],
            ["Volume", "Out", "Device Target", "Output", "Ch02 CC 007"]
        );
        assert_eq!(cells[5], "B.Play=1");
    }

    #[test]
    fn learn_takes_only_the_selected_devices_events() {
        let keyboard = Device::keyboard();
        assert!(source_of(Some(&keyboard), None, KEYBOARD));
        assert!(!source_of(Some(&keyboard), None, "DDJ-FLX4"));
        let flx4 = Device::midi("x", Some("DDJ-FLX4".into()), None);
        assert!(source_of(Some(&flx4), None, "DDJ-FLX4"));
        assert!(!source_of(Some(&flx4), None, "Other"));
        let any = Device::midi("x", None, None);
        assert!(source_of(Some(&any), None, "Other"));
        assert!(!source_of(Some(&any), None, KEYBOARD));
        assert!(source_of(None, Some("s4mk3"), "s4mk3"));
        assert!(!source_of(None, None, "s4mk3"));
    }

    #[test]
    fn a_learned_control_goes_to_the_pending_command_with_the_devices_port() {
        let mut c = Controls::detached();
        c.set.sync_devices();
        c.set
            .devices
            .push(Device::midi("x", Some("P".into()), Some("Q".into())));
        c.manager.selected = Some(Selected::Device(1));
        c.manager.pending = Some(Pending {
            action: Action::PlayPause { deck: 0 },
            output: false,
            focus: true,
        });
        c.manager.row = Some(Row::Pending);
        c.learn = Some(Learn::new(Action::PlayPause { deck: 0 }));
        let note = InputEvent {
            input: midi_input(0, MidiKind::Note, 60),
            value: 1.0,
            raw: 127,
            pressed: Some(true),
        };
        assert!(!c.learn_from("Other", &note), "another port");
        assert!(c.learn_from("P", &note));
        let m = c.set.mappings.last().unwrap();
        assert_eq!((m.port.as_deref(), m.focus), (Some("P"), true));
        assert_eq!(c.manager.row, Some(Row::In(c.set.mappings.len() - 1)));
        assert!(c.manager.pending.is_none() && c.learn.is_none());
        c.reset_row();
        assert_eq!(c.manager.row, Some(Row::Pending));
        assert!(c.manager.pending.as_ref().is_some_and(|p| p.focus));
    }
}
