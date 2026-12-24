//! The list of controllers on the Controllers page: what is set up,
//! whether it is plugged in, and adding or removing one.

use crate::toolkit::Space;
use crate::toolkit::text;
use eframe::egui::{self, Color32, Ui};
use fades_control::device::{self, Device, Kind};
use fades_control::profile::Profile;
use fades_control::table::{Owner, Table};

use super::Controls;
use super::manager::{Confirm, Selected};
use crate::i18n::tr;
use crate::modal;
use crate::search_combo::{self, Entry};

/// The dot of a controller that is plugged in (the theme's green).
const CONNECTED: Color32 = Color32::from_rgb(0x00, 0xA8, 0x73);
const ROW_HEIGHT: f32 = 26.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Type {
    Keyboard,
    Midi,
    Native,
}

impl Type {
    fn of(kind: Kind) -> Self {
        match kind {
            Kind::Keyboard => Self::Keyboard,
            Kind::Midi => Self::Midi,
        }
    }

    pub(super) fn label(self) -> &'static str {
        tr(match self {
            Self::Keyboard => "Keyboard",
            Self::Midi => "MIDI",
            Self::Native => "Native device",
        })
    }
}

/// A controller in the list.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Row {
    pub pick: Selected,
    pub name: String,
    /// The comment that tells two units apart; empty for none.
    pub comment: String,
    pub kind: Type,
    pub connected: bool,
    /// Connected through the bridge box, not to this device itself.
    pub through_bridge: bool,
}

impl Row {
    /// What stands after the name: the comment, and the way it is connected.
    fn note(&self) -> String {
        let bridge = if self.through_bridge {
            tr("via Fades bridge")
        } else {
            ""
        };
        let parts = [self.comment.as_str(), bridge];
        parts
            .map(str::trim)
            .into_iter()
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

/// What a row's own buttons asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowAction {
    Pick,
    Learn,
    Duplicate,
    Remove,
}

/// What Add… puts in the list.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Add {
    Keyboard,
    GenericMidi,
    Profile(usize),
    Native(&'static str),
}

/// Whether a MIDI controller listening on `in_port` (`None`: every port)
/// has its port open.
fn midi_connected(in_port: Option<&str>, open: &[&str]) -> bool {
    match in_port {
        Some(port) => open.contains(&port),
        None => !open.is_empty(),
    }
}

/// The native controllers a setup saved before the list used: those whose
/// mapping the user changed. The others join the list once plugged in.
pub(super) fn old_setup_natives(tables: &[Table]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for t in tables.iter().filter(|t| !t.untouched) {
        if let Owner::Native(name) = &t.owner
            && !names.contains(name)
        {
            names.push(name.clone());
        }
    }
    names
}

/// The native models plugged in that join the list by themselves: those
/// neither in it nor taken out of it before.
pub(super) fn first_seen(
    plugged: &[&'static str],
    listed: &[String],
    removed: &[String],
) -> Vec<&'static str> {
    let known = |name: &str| listed.iter().chain(removed).any(|n| n == name);
    plugged.iter().copied().filter(|n| !known(n)).collect()
}

/// The In-Port for one more unit of a model: a port of the model that is
/// plugged in, then one whose name holds the model's port (a second unit
/// shows up as "Name #2" or "2- Name"), then the model's own ports; the
/// first that no controller uses. `None` when every one is taken.
pub(super) fn instance_port(model: &[String], present: &[String], used: &[&str]) -> Option<String> {
    let exact = present.iter().filter(|p| model.contains(p));
    let similar = present
        .iter()
        .filter(|p| model.iter().any(|m| p.contains(m.as_str())));
    exact
        .chain(similar)
        .chain(model)
        .find(|p| !used.contains(&p.as_str()))
        .cloned()
}

/// The native models Add… offers: the drivers not in the list yet.
pub(super) fn offered_natives(drivers: &[&'static str], listed: &[String]) -> Vec<&'static str> {
    drivers
        .iter()
        .copied()
        .filter(|d| !listed.iter().any(|l| l == d))
        .collect()
}

impl Controls {
    /// The native controllers in the list, by model name.
    pub(super) fn listed_natives(&self) -> &[String] {
        self.set.natives.as_deref().unwrap_or_default()
    }

    pub(super) fn is_listed_native(&self, name: &str) -> bool {
        self.listed_natives().iter().any(|n| n == name)
    }

    /// Gives a setup saved before the list its native controllers.
    pub(super) fn list_old_natives(&mut self) {
        if self.set.natives.is_none() {
            self.set.natives = Some(old_setup_natives(&self.set.tables));
        }
    }

    /// Reads a setup an older version saved: its native controllers, and
    /// whose each of their rows is.
    pub(super) fn read_old_natives(&mut self) {
        self.list_old_natives();
        self.set.own_native_rows();
    }

    /// Puts a native controller in the list the first time it is plugged
    /// in; one taken out of the list stays out.
    pub(super) fn list_new_natives(&mut self) {
        let plugged: Vec<&'static str> = self
            .devices
            .iter()
            .filter(|d| d.present())
            .map(|d| d.name())
            .collect();
        let new = first_seen(&plugged, self.listed_natives(), &self.set.removed_natives);
        if new.is_empty() {
            return;
        }
        for name in new {
            self.list_native(name);
        }
        self.save();
    }

    /// Puts the native controller `name` in the list and takes the device.
    pub(super) fn list_native(&mut self, name: &'static str) {
        self.set.removed_natives.retain(|n| n != name);
        if !self.is_listed_native(name) {
            self.set
                .natives
                .get_or_insert_default()
                .push(name.to_owned());
        }
        self.hold_listed_natives();
    }

    /// The drivers of the controllers in the list take their device; the
    /// others leave it alone, free to be used as a MIDI controller.
    pub(super) fn hold_listed_natives(&mut self) {
        let listed = self.set.natives.as_deref().unwrap_or_default();
        for d in &mut self.devices {
            let on = listed.iter().any(|n| n == d.name());
            d.hold(on);
        }
    }

    /// The list in words, for the app's tests: each controller's name and
    /// type, and the native models set up.
    #[cfg(test)]
    pub fn listed(&self) -> (Vec<(String, &'static str)>, Vec<String>) {
        let rows = self.list_rows();
        let rows = rows.into_iter().map(|r| (r.name, r.kind.label())).collect();
        (rows, self.listed_natives().to_vec())
    }

    pub(super) fn list_rows(&self) -> Vec<Row> {
        let open: Vec<&str> = self.ports.iter().map(|p| p.name.as_str()).collect();
        let mut rows: Vec<Row> = self
            .set
            .devices
            .iter()
            .enumerate()
            .map(|(i, d)| {
                let port = d.in_port.as_deref();
                let heard = d.kind == Kind::Midi && midi_connected(port, &open);
                Row {
                    pick: Selected::Device(i),
                    name: d.name.clone(),
                    comment: d.comment.trim().to_owned(),
                    kind: Type::of(d.kind),
                    connected: d.kind == Kind::Keyboard || heard,
                    through_bridge: heard
                        && port.is_some_and(fades_control::tunnel::is_box_midi_port),
                }
            })
            .collect();
        for name in self.listed_natives() {
            if let Some(d) = self.devices.iter().find(|d| d.name() == name) {
                rows.push(Row {
                    pick: Selected::Native(d.name()),
                    name: d.name().to_owned(),
                    comment: String::new(),
                    kind: Type::Native,
                    connected: d.connected(),
                    through_bridge: d.through_bridge(),
                });
            }
        }
        rows
    }

    /// The list, each row with its own Learn, Duplicate and Remove, and
    /// under it the + that adds one and the .tsi import.
    pub(super) fn controller_list(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let rows = self.list_rows();
        let learning = self.learning();
        let mut asked = None;
        for row in &rows {
            let chosen = self.manager.selected.as_ref() == Some(&row.pick);
            if let Some(action) = list_row(ui, row, chosen, chosen && learning) {
                asked = Some((row.pick.clone(), action));
            }
        }
        if rows.is_empty() {
            text::note(ui, tr("No controller set up: add one."));
        }
        if let Some((pick, action)) = asked {
            self.act_on_row(&pick, action);
        }
        ui.add_space(Space::S);
        let mut add = None;
        ui.horizontal(|ui| {
            add = self.add_menu(ui);
            if ui
                .add(crate::toolkit::Button::new(tr("Import .tsi…")))
                .on_hover_text(tr(
                    "Adds the controllers of a .tsi settings file with their mappings (the file is only read)",
                ))
                .clicked()
            {
                self.import_tsi(ctx);
            }
        });
        if let Some(add) = add {
            self.add(add);
        }
    }

    /// A row's button: it chooses the row's controller, then acts on it.
    fn act_on_row(&mut self, pick: &Selected, action: RowAction) {
        let learning = self.learning();
        let was_chosen = self.manager.selected.as_ref() == Some(pick);
        self.select(pick.clone());
        match action {
            RowAction::Pick => {}
            RowAction::Learn => self.set_learning(!(learning && was_chosen)),
            RowAction::Duplicate => {
                if let Selected::Device(i) = *pick {
                    self.duplicate_device(i);
                }
            }
            RowAction::Remove => self.ask_remove(),
        }
    }

    fn add_menu(&self, ui: &mut Ui) -> Option<Add> {
        let mut entries = Vec::new();
        let has_keyboard = self.set.devices.iter().any(|d| d.kind == Kind::Keyboard);
        let drivers: Vec<&'static str> = self.devices.iter().map(|d| d.name()).collect();
        let natives = offered_natives(&drivers, self.listed_natives());
        if !natives.is_empty() {
            entries.push(Entry::Heading(tr("Native devices").to_owned()));
            for name in natives {
                let tested = fades_control::profile::native_tested(name);
                entries.push(
                    Entry::item(Add::Native(name), name, false)
                        .with_hint(super::manager::hint("", tested)),
                );
            }
        }
        entries.push(Entry::Heading(
            tr("MIDI models: with their mappings").to_owned(),
        ));
        for (i, p) in self.profiles.iter().enumerate() {
            entries.push(
                Entry::item(Add::Profile(i), p.name(), false)
                    .with_hint(super::manager::hint(&p.notes, p.tested)),
            );
        }
        entries.push(Entry::Heading(tr("Generic").to_owned()));
        entries.push(
            Entry::item(Add::GenericMidi, tr(device::GENERIC_MIDI), false).with_hint(tr(
                "Your own MIDI hardware: pick its In-Port, then Add In… and Learn each control",
            )),
        );
        if !has_keyboard {
            entries.push(Entry::item(Add::Keyboard, tr(device::KEYBOARD), false));
        }
        let plus = crate::toolkit::add_button(ui, "Add a controller");
        search_combo::from_button(ui, &plus, 200.0, &entries)
    }

    fn add(&mut self, add: Add) {
        match add {
            Add::Keyboard => {
                self.set.add_keyboard();
                self.select(Selected::Device(0));
                self.save();
            }
            Add::GenericMidi => self.add_generic(),
            Add::Profile(i) => {
                if let Some(profile) = self.profiles.get(i).cloned() {
                    self.add_model(&profile);
                }
            }
            Add::Native(name) => {
                self.list_native(name);
                self.select(Selected::Native(name));
                self.save();
            }
        }
    }

    fn add_generic(&mut self) {
        let used: Vec<&str> = self
            .set
            .devices
            .iter()
            .filter_map(|d| d.in_port.as_deref())
            .collect();
        let input = self
            .input_ports()
            .into_iter()
            .find(|p| !used.contains(&p.as_str()));
        let output = input.clone().filter(|p| self.output_ports().contains(p));
        self.set.devices.push(Device::midi(
            device::GENERIC_MIDI,
            input.clone(),
            output.clone(),
        ));
        self.set.sync_devices();
        self.want_ports(input.as_deref(), output.as_deref());
        self.select(Selected::Device(self.set.devices.len() - 1));
        self.manager.focus_name = true;
        self.save();
    }

    /// Adds one more unit of a MIDI model, next to those already there.
    fn add_model(&mut self, profile: &Profile) {
        let used: Vec<&str> = self
            .set
            .devices
            .iter()
            .filter_map(|d| d.in_port.as_deref())
            .collect();
        let free = instance_port(&profile.ports, &self.input_ports(), &used);
        let input = free
            .clone()
            .or_else(|| profile.ports.first().cloned())
            .unwrap_or_default();
        let output = super::profiles::output_for(profile, &input, &self.output_ports());
        let i = self.set.add_instance(profile, &input, &output);
        self.want_ports(Some(&input), Some(&output));
        self.message = Some(match free {
            Some(_) => format!("Added {}", profile.name()),
            None => format!(
                "Added {}: it shares its In-Port with another controller; pick its own below",
                profile.name()
            ),
        });
        self.audio_offer.clone_from(&profile.audio);
        self.setup_offer = None;
        self.select(Selected::Device(i));
        self.save();
    }

    /// Opens the ports a new controller listens and answers on.
    fn want_ports(&mut self, input: Option<&str>, output: Option<&str>) {
        if let Some(input) = input.filter(|p| !p.is_empty())
            && !self.set.midi_inputs.iter().any(|p| p == input)
        {
            self.set.midi_inputs.push(input.to_owned());
        }
        if let Some(output) = output.filter(|p| !p.is_empty())
            && !self.set.midi_outputs.iter().any(|p| p == output)
        {
            self.set.midi_outputs.push(output.to_owned());
        }
        self.ask_ports();
    }

    /// Closes an In-Port no controller listens on any more.
    pub(super) fn release_in(&mut self, port: &str) {
        if self
            .set
            .devices
            .iter()
            .any(|d| d.in_port.as_deref() == Some(port))
        {
            return;
        }
        self.set.midi_inputs.retain(|p| p != port);
        self.retire_inputs(|p| p != port);
    }

    /// Closes an Out-Port no controller answers on any more.
    pub(super) fn release_out(&mut self, port: &str) {
        if self
            .set
            .devices
            .iter()
            .any(|d| d.out_port.as_deref() == Some(port))
        {
            return;
        }
        self.set.midi_outputs.retain(|p| p != port);
        self.close_output_named(port);
    }

    fn ask_remove(&mut self) {
        let (text, confirm) = match self.manager.selected {
            Some(Selected::Device(i)) => match self.set.devices.get(i) {
                Some(d) => (
                    format!(
                        "Remove {} and its mappings? A known model plugged in later is added again with its stock mapping.",
                        d.title()
                    ),
                    Confirm::RemoveDevice(i),
                ),
                None => return,
            },
            Some(Selected::Native(name)) => (
                format!(
                    "Remove {name}? Its mappings are kept for when you add it again. Until then it can be used as a MIDI controller."
                ),
                Confirm::RemoveNative(name),
            ),
            None => return,
        };
        self.manager.ask = Some(modal::Ask::destructive(
            tr("Remove controller"),
            text,
            "Remove",
            confirm,
        ));
    }

    pub(super) fn remove_device(&mut self, i: usize) {
        let Some(d) = self.set.devices.get(i).cloned() else {
            return;
        };
        self.set.remove_device(i);
        if let Some(port) = &d.in_port {
            self.release_in(port);
        }
        if let Some(port) = &d.out_port {
            self.release_out(port);
        }
        self.manager.selected = None;
        self.resend_leds();
        self.save();
    }

    /// Takes a native controller out of the list, and keeps it out: its
    /// device is let go of. Its mappings stay, unused, for when it is added
    /// again.
    pub(super) fn remove_native(&mut self, name: &'static str) {
        if let Some(natives) = &mut self.set.natives {
            natives.retain(|n| n != name);
        }
        if !self.set.removed_natives.iter().any(|n| n == name) {
            self.set.removed_natives.push(name.to_owned());
        }
        self.hold_listed_natives();
        self.manager.selected = None;
        self.save();
    }
}

/// One controller in the list: its connected dot, name and type; the one
/// chosen is lit in the mode blue.
/// One controller's row: its connection dot, name, comment and type, and
/// its own buttons at the right: Learn, Duplicate (a MIDI controller's
/// only) and Remove. `learning`: Learn is on for this row. What was asked.
fn list_row(ui: &mut Ui, row: &Row, chosen: bool, learning: bool) -> Option<RowAction> {
    use crate::toolkit::{Button, Icon};
    let p = crate::toolkit::palette();
    let size = egui::vec2(ui.available_width().min(560.0), ROW_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let painter = ui.painter_at(rect);
    if chosen {
        painter.rect_filled(rect, 0.0, p.lit);
    } else if response.hovered() {
        painter.rect_filled(rect, 0.0, p.control_hover);
    }
    let ink = if chosen {
        crate::toolkit::ink_on(p.lit)
    } else {
        p.text
    };
    let faint = if chosen { ink } else { p.text_dim };
    let dot = rect.left_center() + egui::vec2(12.0, 0.0);
    let fill = if row.connected {
        CONNECTED
    } else {
        p.text_faint
    };
    painter.circle_filled(dot, 4.0, fill);
    let name = painter.text(
        rect.left_center() + egui::vec2(26.0, 0.0),
        egui::Align2::LEFT_CENTER,
        &row.name,
        crate::toolkit::sans(crate::toolkit::Type::BODY),
        ink,
    );
    let note = row.note();
    if !note.is_empty() {
        painter.text(
            name.right_center() + egui::vec2(Space::M, 0.0),
            egui::Align2::LEFT_CENTER,
            note,
            crate::toolkit::sans(crate::toolkit::Type::BODY),
            faint,
        );
    }
    // The buttons, right to left: Remove, Duplicate, Learn.
    let side = ROW_HEIGHT - 4.0;
    let slot = |n: f32| {
        let right = rect.right() - 2.0 - n * (side + 2.0);
        egui::Rect::from_min_size(
            egui::pos2(right - side, rect.center().y - side / 2.0),
            egui::vec2(side, side),
        )
    };
    let mut asked = None;
    let button = Button::icon(Icon::Trash).size(egui::vec2(side, side));
    if ui
        .put(slot(0.0), button)
        .on_hover_text(tr("Remove this controller"))
        .clicked()
    {
        asked = Some(RowAction::Remove);
    }
    if row.kind == Type::Midi {
        let button = Button::icon(Icon::Copy).size(egui::vec2(side, side));
        if ui
            .put(slot(1.0), button)
            .on_hover_text(tr(
                "Another one of this controller with the same mappings, for a second unit: give it its own In-Port",
            ))
            .clicked()
        {
            asked = Some(RowAction::Duplicate);
        }
    }
    let button = Button::icon(Icon::Wand)
        .lit(learning)
        .size(egui::vec2(side, side));
    if ui
        .put(slot(2.0), button)
        .on_hover_text(tr(
            "MIDI learn: click a control on screen, then move one on the controller (Esc leaves)",
        ))
        .clicked()
    {
        asked = Some(RowAction::Learn);
    }
    painter.text(
        slot(2.0).left_center() - egui::vec2(Space::M, 0.0),
        egui::Align2::RIGHT_CENTER,
        row.kind.label().to_uppercase(),
        crate::toolkit::digits(crate::toolkit::Type::SMALL),
        faint,
    );
    let state = if row.connected {
        tr("Connected")
    } else {
        tr("Not connected")
    };
    let picked = response
        .on_hover_text(format!("{} · {state}", row.kind.label()))
        .clicked();
    asked.or(picked.then_some(RowAction::Pick))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|n| (*n).to_owned()).collect()
    }

    #[test]
    fn a_controller_behind_the_bridge_says_so_after_its_name() {
        let row = |comment: &str, through_bridge| Row {
            pick: Selected::Device(0),
            name: "X1".into(),
            comment: comment.into(),
            kind: Type::Midi,
            connected: true,
            through_bridge,
        };
        assert_eq!(row("", false).note(), "");
        assert_eq!(row("left", false).note(), "left");
        assert_eq!(row("", true).note(), "via Fades bridge");
        assert_eq!(row("left", true).note(), "left · via Fades bridge");
    }

    #[test]
    fn a_midi_controller_is_connected_while_its_port_is_open() {
        assert!(midi_connected(Some("X1"), &["X1", "Y"]));
        assert!(!midi_connected(Some("X1"), &["Y"]));
        assert!(midi_connected(None, &["Y"]), "every port");
        assert!(!midi_connected(None, &[]));
    }

    #[test]
    fn an_old_setup_lists_the_native_controllers_it_changed() {
        let table = |owner: Owner, untouched| Table {
            id: 1,
            owner,
            name: String::new(),
            stock: None,
            untouched,
            active: true,
            mappings: Vec::new(),
            outputs: Vec::new(),
        };
        let tables = vec![
            table(Owner::Native("S4".into()), false),
            table(Owner::Native("S4".into()), true),
            table(Owner::Native("X1".into()), true),
            table(Owner::Device(3), false),
        ];
        assert_eq!(old_setup_natives(&tables), s(&["S4"]));
    }

    #[test]
    fn a_controller_joins_by_itself_the_first_time_it_is_seen() {
        let none = Vec::<&str>::new();
        assert_eq!(first_seen(&["S4", "X1"], &s(&["S4"]), &[]), ["X1"]);
        assert_eq!(first_seen(&["S4"], &s(&["S4"]), &[]), none, "in the list");
        assert_eq!(first_seen(&["X1"], &[], &s(&["X1"])), none, "taken out");
        assert_eq!(first_seen(&[], &[], &[]), none);
    }

    #[test]
    fn a_second_unit_gets_a_port_of_its_own() {
        let model = s(&["DDJ-FLX4"]);
        let present = s(&["DDJ-FLX4", "DDJ-FLX4 #2", "Other"]);
        assert_eq!(
            instance_port(&model, &present, &[]).as_deref(),
            Some("DDJ-FLX4")
        );
        assert_eq!(
            instance_port(&model, &present, &["DDJ-FLX4"]).as_deref(),
            Some("DDJ-FLX4 #2")
        );
        assert_eq!(
            instance_port(&model, &[], &[]).as_deref(),
            Some("DDJ-FLX4"),
            "not plugged in yet"
        );
        assert_eq!(
            instance_port(&model, &present, &["DDJ-FLX4", "DDJ-FLX4 #2"]),
            None
        );
    }

    #[test]
    fn add_offers_the_native_models_not_in_the_list() {
        assert_eq!(offered_natives(&["S4", "X1"], &s(&["S4"])), vec!["X1"]);
        assert_eq!(offered_natives(&["S4"], &s(&["S4"])), Vec::<&str>::new());
    }

    #[test]
    fn rows_show_each_controller_with_its_type() {
        let mut c = Controls::detached();
        c.set.sync_devices();
        c.set
            .devices
            .push(Device::midi("Knobs", Some("K".into()), None));
        let rows = c.list_rows();
        let kinds: Vec<(String, Type, bool)> = rows
            .iter()
            .map(|r| (r.name.clone(), r.kind, r.connected))
            .collect();
        assert_eq!(
            kinds,
            vec![
                (device::KEYBOARD.to_owned(), Type::Keyboard, true),
                ("Knobs".to_owned(), Type::Midi, false),
            ]
        );
        assert_eq!(rows[1].pick, Selected::Device(1));
    }

    #[test]
    fn a_rows_buttons_choose_its_controller_and_act_on_it() {
        let mut c = Controls::detached();
        c.set.sync_devices();
        c.set
            .devices
            .push(Device::midi("Knobs", Some("K".into()), None));
        c.act_on_row(&Selected::Device(1), RowAction::Duplicate);
        assert_eq!(c.set.devices.len(), 3, "a second unit");
        assert_eq!(
            c.manager.selected,
            Some(Selected::Device(2)),
            "the copy chosen"
        );
        c.act_on_row(&Selected::Device(1), RowAction::Learn);
        assert_eq!(c.manager.selected, Some(Selected::Device(1)));
        assert!(c.learning());
        c.act_on_row(&Selected::Device(1), RowAction::Learn);
        assert!(!c.learning(), "its Learn again: off");
        c.act_on_row(&Selected::Device(0), RowAction::Remove);
        assert_eq!(c.manager.selected, Some(Selected::Device(0)));
        assert!(c.manager.ask.is_some(), "asked before removing");
        assert_eq!(c.set.devices.len(), 3, "nothing removed yet");
    }

    #[test]
    fn a_row_shows_the_comment_apart_from_the_name() {
        let mut c = Controls::detached();
        c.set.sync_devices();
        let mut knobs = Device::midi("Knobs", Some("K".into()), None);
        knobs.comment = " left ".into();
        c.set.devices.push(knobs);
        let rows = c.list_rows();
        assert_eq!(
            (rows[1].name.as_str(), rows[1].comment.as_str()),
            ("Knobs", "left")
        );
        assert_eq!(rows[0].comment, "", "none");
    }

    #[test]
    fn two_units_of_one_model_and_removing_one() {
        let mut c = Controls::detached();
        c.set.sync_devices();
        let flx4 = fades_control::profile::for_port("DDJ-FLX4").unwrap();
        let i = c
            .profiles
            .iter()
            .position(|p| p.name() == flx4.name())
            .unwrap();
        c.add(Add::Profile(i));
        c.add(Add::Profile(i));
        let units: Vec<&Device> = c
            .set
            .devices
            .iter()
            .filter(|d| d.name == flx4.name())
            .collect();
        assert_eq!(units.len(), 2);
        assert_ne!(units[0].id, units[1].id);
        let first = units[0].clone();
        let rows = c.set.mappings.iter().filter(|m| first.owns(m)).count();
        assert!(rows > 0);
        assert_eq!(c.manager.selected, Some(Selected::Device(2)), "the new one");
        c.remove_device(2);
        assert_eq!(c.set.devices.len(), 2);
        assert_eq!(
            c.set.mappings.iter().filter(|m| first.owns(m)).count(),
            rows
        );
        assert!(
            c.set.midi_inputs.iter().any(|p| p == "DDJ-FLX4"),
            "still used"
        );
    }

    #[test]
    fn the_keyboard_can_be_removed_and_added_again() {
        let mut c = Controls::detached();
        c.set.sync_devices();
        c.remove_device(0);
        c.sync_tables();
        assert_eq!(c.list_rows(), Vec::new());
        c.add(Add::Keyboard);
        c.sync_tables();
        let rows = c.list_rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, Type::Keyboard);
        assert_eq!(
            c.set.mappings.len(),
            fades_control::MappingSet::default_keyboard().len()
        );
    }
}
