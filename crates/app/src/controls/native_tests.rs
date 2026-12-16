//! Native controllers side by side: each one's mapping is its own, though
//! models share the names of their controls. The drivers have no device
//! behind them.

use std::cell::Cell;
use std::rc::Rc;

use fades_control::controller::Controller;
use fades_control::kontrol::{self, s4mk2, x1mk2};
use fades_control::modifier::{Condition, MAX};
use fades_control::s4mk3::Layout;
use fades_control::table::Owner;
use fades_control::{Action, Input, InputEvent, Interaction, Mapping, MappingSet, Trigger};

use super::Controls;
use super::manager::{Row, Selected};

const S4: &str = s4mk2::NAME;
const X1: &str = x1mk2::NAME;

/// A native driver without a device: plugged in or not, as told, and
/// connected while it is plugged in and held.
struct Fake {
    layout: &'static Layout,
    plugged: Rc<Cell<bool>>,
    held: Rc<Cell<bool>>,
}

impl Fake {
    fn plugged(name: &str) -> Self {
        Self {
            layout: layout(name),
            plugged: Rc::new(Cell::new(true)),
            held: Rc::default(),
        }
    }
}

impl Controller for Fake {
    fn name(&self) -> &'static str {
        self.layout.name
    }
    fn source(&self) -> &'static str {
        self.layout.source
    }
    fn connected(&self) -> bool {
        self.plugged.get() && self.held.get()
    }
    fn present(&self) -> bool {
        self.plugged.get()
    }
    fn hold(&mut self, on: bool) {
        self.held.set(on);
    }
    fn default_mappings(&self) -> Vec<Mapping> {
        (self.layout.default_mappings)()
    }
    fn upgrade_mapping(&self, m: &Mapping) -> Option<Mapping> {
        self.layout.upgrade.and_then(|upgrade| upgrade(m))
    }
    fn owns_input(&self, input: &Input) -> bool {
        matches!(input, Input::Hid(name) if self.layout.has(name))
    }
}

fn layout(name: &str) -> &'static Layout {
    kontrol::layout(name).expect("a known model")
}

fn row(name: &str, action: Action, interaction: Interaction) -> Mapping {
    Mapping::new(Input::Hid(name.into()), action, interaction)
}

fn shifted(mut m: Mapping) -> Mapping {
    m.gate.conditions = vec![Condition {
        modifier: 0,
        value: MAX,
    }];
    m
}

/// A person's own S4 MK2 mapping: a SHIFT layer on controls the X1 MK2
/// has too.
fn own_s4_rows() -> Vec<Mapping> {
    let shift = Action::Modifier { index: 0 };
    vec![
        row("Left.Shift", shift, Interaction::Hold),
        row("Left.Sync", Action::Sync { deck: 0 }, Interaction::Toggle),
        shifted(row(
            "Left.Sync",
            Action::PhaseSync { deck: 0 },
            Interaction::Trigger,
        )),
        row(
            "Left.FX.Knob 4",
            Action::FxKnob { unit: 1, knob: 0 },
            Interaction::Direct,
        ),
        shifted(row(
            "Left.FX.Knob 4",
            Action::FxSelect { unit: 0, slot: 2 },
            Interaction::Direct,
        )),
        row(
            "Mixer.A.Cue",
            Action::MonitorCue { channel: 0 },
            Interaction::Toggle,
        ),
    ]
}

/// The table of `name` as older versions saved it: no row says whose it is.
fn table(id: u32, name: &str, untouched: bool) -> String {
    let suffix = if untouched { "" } else { " (custom)" };
    format!(
        r#"{{"id":{id},"owner":{{"Native":"{name}"}},"name":"{name}{suffix}","stock":"{name}","untouched":{untouched},"active":true}}"#
    )
}

/// The setup an older version saved: the S4 MK2 with its own mapping, the
/// X1 MK2 never plugged in, with its stock one.
fn saved_before() -> MappingSet {
    let rows = serde_json::to_string(&own_s4_rows()).expect("rows");
    let text = format!(
        r#"{{"mappings":{rows},"midi_inputs":[],"tables":[{},{}],"natives":["{S4}"]}}"#,
        table(1, S4, false),
        table(2, X1, true),
    );
    let (set, skipped) = MappingSet::from_json(&text).expect("readable");
    assert_eq!(skipped, 0);
    set
}

/// What the app does each frame with the controllers plugged in.
fn frame(c: &mut Controls) {
    c.list_new_natives();
    c.merge_default_mappings();
}

/// The S4 MK2 with the person's own mapping, then the X1 MK2 plugged in.
fn both() -> Controls {
    let mut c = Controls::detached_with(saved_before());
    c.plug(Box::new(Fake::plugged(S4)));
    c.refresh_stock_tables();
    frame(&mut c);
    c.plug(Box::new(Fake::plugged(X1)));
    frame(&mut c);
    c
}

fn item(c: &Controls, name: &str) -> String {
    let key = super::sync::key_of(
        &fades_control::table::For::Native(name.to_owned()),
        "",
        &format!("{name} (custom)"),
    );
    c.sync_item(&key)
        .expect("the controller's own mapping")
        .text
}

fn turned(name: &str, value: f32) -> InputEvent {
    InputEvent {
        input: Input::Hid(name.into()),
        value,
        raw: 0,
        pressed: None,
    }
}

fn untouched(c: &Controls, name: &str) -> bool {
    let table = c.set.active_table(&Owner::Native(name.to_owned()));
    c.set.tables[table.expect("a table in use")].untouched
}

#[test]
fn a_second_controller_plugged_in_leaves_the_first_one_s_rows() {
    let mut alone = Controls::detached_with(saved_before());
    alone.plug(Box::new(Fake::plugged(S4)));
    frame(&mut alone);
    let before = item(&alone, S4);
    let mut c = both();
    assert_eq!(item(&c, S4), before, "every row, in its order");
    for m in own_s4_rows() {
        let kept = |k: &&Mapping| {
            k.input == m.input && k.action == m.action && k.gate.conditions == m.gate.conditions
        };
        assert!(c.set.mappings.iter().any(|k| kept(&k)), "{m:?}");
    }
    c.manager.selected = Some(Selected::Native(X1));
    let stock = (layout(X1).default_mappings)();
    assert_eq!(c.rows().len(), stock.len(), "the X1 MK2 has its stock rows");
}

#[test]
fn an_event_runs_only_the_rows_of_the_controller_it_came_from() {
    let mut c = both();
    let s4 = layout(S4).source;
    let x1 = layout(X1).source;
    let event = turned("Left.FX.Knob 4", 0.5);
    let own = [(Action::FxKnob { unit: 1, knob: 0 }, Trigger::Set(0.5))];
    assert_eq!(c.map(s4, &event), own, "the person's own row");
    assert_eq!(c.peek(s4, &event), own);
    let stock: Vec<Action> = (layout(X1).default_mappings)()
        .into_iter()
        .filter(|m| m.input == event.input)
        .map(|m| m.action)
        .collect();
    assert_eq!(stock.len(), 1);
    assert_eq!(c.map(x1, &event), [(stock[0], Trigger::Set(0.5))]);
    assert_eq!(c.peek(x1, &event), [(stock[0], Trigger::Set(0.5))]);
}

#[test]
fn a_learn_on_screen_changes_only_the_controller_moved() {
    let mut c = both();
    let before = item(&c, S4);
    c.set_learning(true);
    c.learn_click(Action::RecordGain);
    let event = turned("Left.FX.Knob 4", 0.5);
    assert!(c.learn_on_screen(layout(X1).source, &event));
    c.set_learning(false);
    assert_eq!(item(&c, S4), before, "the S4 MK2 keeps its mapping");
    assert!(!untouched(&c, X1), "the X1 MK2 has its own now");
    let learned = [(Action::RecordGain, Trigger::Set(0.5))];
    assert_eq!(c.map(layout(X1).source, &event), learned);
    assert_ne!(c.map(layout(S4).source, &event), learned);
}

#[test]
fn a_learn_in_the_manager_changes_only_the_controller_chosen() {
    let mut c = both();
    let before = item(&c, S4);
    c.manager.selected = Some(Selected::Native(X1));
    let action = Action::RecordGain;
    c.manager.pending = Some(super::manager::Pending {
        action,
        output: false,
        focus: false,
    });
    c.manager.row = Some(Row::Pending);
    c.learn = Some(fades_control::Learn::new(action));
    let event = turned("Left.FX.Knob 4", 0.5);
    assert!(c.learn_from(layout(X1).source, &event));
    assert_eq!(item(&c, S4), before);
    assert!(!untouched(&c, X1));
    let fired = |c: &mut Controls, name: &str| {
        let out = c.map(layout(name).source, &event);
        out.iter().any(|&(a, _)| a == action)
    };
    assert!(fired(&mut c, X1));
    assert!(!fired(&mut c, S4));
}

#[test]
fn restoring_one_controller_s_stock_mapping_leaves_the_other_s() {
    let mut c = both();
    let before = item(&c, S4);
    c.use_stock_of(&Owner::Native(X1.to_owned()));
    assert_eq!(item(&c, S4), before);
}

/// An X1 MK2 on its driver: what the tests plug, unplug and look at.
struct Unit {
    plugged: Rc<Cell<bool>>,
    held: Rc<Cell<bool>>,
}

/// The app started on `set`, with an X1 MK2's driver.
fn started(set: MappingSet, plugged: bool) -> (Controls, Unit) {
    let mut c = Controls::detached_with(set);
    let driver = Fake::plugged(X1);
    driver.plugged.set(plugged);
    let unit = Unit {
        plugged: Rc::clone(&driver.plugged),
        held: Rc::clone(&driver.held),
    };
    c.plug(Box::new(driver));
    (c, unit)
}

/// The app closed and started again on what it saved.
fn restarted(c: &Controls, plugged: bool) -> (Controls, Unit) {
    let text = c.set.to_json().expect("saved");
    let (set, skipped) = MappingSet::from_json(&text).expect("readable");
    assert_eq!(skipped, 0);
    started(set, plugged)
}

fn knob() -> InputEvent {
    turned("Left.FX.Knob 4", 0.5)
}

#[test]
fn a_controller_seen_for_the_first_time_is_listed_and_taken() {
    let (mut c, x1) = started(MappingSet::default(), false);
    frame(&mut c);
    assert!(!c.is_listed_native(X1));
    assert!(!x1.held.get(), "not in the list: its device is left alone");
    x1.plugged.set(true);
    frame(&mut c);
    assert!(c.is_listed_native(X1) && x1.held.get());
    assert!(c.native_connected(X1));
    frame(&mut c);
    assert_ne!(c.map(layout(X1).source, &knob()), []);
}

#[test]
fn a_controller_taken_out_of_the_list_is_let_go_of_and_stays_out() {
    let (mut c, x1) = started(MappingSet::default(), true);
    frame(&mut c);
    assert!(x1.held.get());
    c.remove_native(X1);
    assert!(!x1.held.get(), "at once");
    frame(&mut c);
    assert!(!c.is_listed_native(X1), "still plugged in");
    x1.plugged.set(false);
    frame(&mut c);
    x1.plugged.set(true);
    frame(&mut c);
    assert!(
        !c.is_listed_native(X1) && !x1.held.get(),
        "plugged in again"
    );
    assert_eq!(c.map(layout(X1).source, &knob()), []);
    let (mut c, x1) = restarted(&c, true);
    frame(&mut c);
    assert!(!c.is_listed_native(X1) && !x1.held.get(), "after a restart");
}

#[test]
fn a_controller_added_again_has_its_own_mappings_back() {
    let (mut c, _) = started(MappingSet::default(), true);
    frame(&mut c);
    c.sync_tables();
    c.set_learning(true);
    c.learn_click(Action::RecordGain);
    assert!(c.learn_on_screen(layout(X1).source, &knob()));
    c.set_learning(false);
    let learned = [(Action::RecordGain, Trigger::Set(0.5))];
    let tables = c.set.tables.clone();
    let before = item(&c, X1);
    assert!(c.is_mapped(Action::RecordGain));
    c.remove_native(X1);
    assert!(!c.is_mapped(Action::RecordGain), "its rows do not run");
    assert_eq!(c.set.tables, tables, "its mappings are kept");
    let (mut c, x1) = restarted(&c, true);
    frame(&mut c);
    c.list_native(X1);
    assert!(x1.held.get(), "taken again");
    frame(&mut c);
    assert_eq!(item(&c, X1), before);
    assert_eq!(c.map(layout(X1).source, &knob()), learned);
    let (mut c, x1) = restarted(&c, true);
    frame(&mut c);
    assert!(x1.held.get(), "in the list from now on");
}

#[test]
fn an_older_setup_keeps_the_controllers_it_has() {
    let (mut c, _) = started(saved_before(), true);
    c.plug(Box::new(Fake::plugged(S4)));
    assert!(c.native_connected(S4), "listed before: taken at the start");
    frame(&mut c);
    assert!(c.is_listed_native(S4) && c.is_listed_native(X1));
    let older = c.set.to_json().expect("saved");
    assert!(!older.contains("removed_natives"), "nothing taken out");
}
