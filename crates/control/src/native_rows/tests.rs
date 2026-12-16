use crate::controller::Controller;
use crate::kontrol::{f1, s4mk2, x1mk2};
use crate::table::{Owner, Table};
use crate::{Action, Input, InputEvent, Interaction, Mapping, MappingSet, Trigger};

const S4: &str = s4mk2::NAME;
const X1: &str = x1mk2::NAME;

fn row(name: &str, deck: usize) -> Mapping {
    Mapping::new(
        Input::Hid(name.into()),
        Action::Keylock { deck },
        Interaction::Trigger,
    )
}

fn of(name: &str, m: Mapping) -> Mapping {
    m.of_native(Some(name))
}

fn table(id: u32, name: &str, untouched: bool) -> Table {
    Table {
        id,
        owner: Owner::Native(name.into()),
        name: name.into(),
        stock: Some(name.into()),
        untouched,
        active: true,
        mappings: Vec::new(),
        outputs: Vec::new(),
    }
}

/// An older version's setup: the rows name no controller.
fn older(mappings: Vec<Mapping>, tables: Vec<Table>, listed: &[&str]) -> MappingSet {
    MappingSet {
        mappings,
        tables,
        natives: Some(listed.iter().map(|&n| n.to_owned()).collect()),
        ..MappingSet::default()
    }
}

/// The rows of `name`, without whose they are.
fn rows_of(set: &MappingSet, name: &str) -> Vec<Mapping> {
    set.mappings
        .iter()
        .filter(|m| m.native.as_deref() == Some(name))
        .map(|m| m.clone().of_native(None))
        .collect()
}

#[test]
fn older_rows_go_to_the_controller_in_use() {
    let mut key = row("", 3);
    key.input = Input::Key("A".into());
    let rows = vec![row("Left.Shift", 0), key.clone(), row("Left.Sync", 1)];
    let mut set = older(rows.clone(), vec![table(1, S4, false)], &[S4]);
    assert!(set.own_native_rows());
    assert_eq!(
        set.mappings,
        [of(S4, rows[0].clone()), key, of(S4, rows[2].clone())],
        "the keyboard's row is nobody's"
    );
    assert!(!set.own_native_rows(), "once");
}

#[test]
fn older_rows_two_controllers_may_have_are_kept_for_both() {
    let rows = vec![
        row("Left.Sync", 0),
        row("Mixer.A.Cue", 1),
        row("Left.Load", 2),
    ];
    let tables = vec![table(1, S4, false), table(2, X1, false)];
    let mut set = older(rows.clone(), tables, &[S4]);
    set.own_native_rows();
    assert_eq!(rows_of(&set, S4), rows, "all its controls, in order");
    assert_eq!(
        rows_of(&set, X1),
        [rows[0].clone(), rows[2].clone()],
        "the X1 MK2 has no mixer"
    );
}

#[test]
fn an_older_stock_mapping_takes_only_its_stock_rows() {
    let stock = (x1mk2::LAYOUT.default_mappings)();
    let own = row("Left.Sync", 3);
    let mut rows = vec![own.clone()];
    rows.extend(stock.iter().cloned());
    let tables = vec![table(1, S4, false), table(2, X1, true)];
    let mut set = older(rows, tables, &[S4, X1]);
    set.own_native_rows();
    assert_eq!(rows_of(&set, X1), stock);
    assert!(rows_of(&set, S4).contains(&own));
}

#[test]
fn a_row_nobody_in_the_list_can_have_stays_and_runs_for_all() {
    let rows = vec![row("Left.Sync", 0)];
    let mut set = older(rows.clone(), Vec::new(), &[]);
    assert!(!set.own_native_rows());
    assert_eq!(set.mappings, rows);
    assert!(rows[0].is_for(Some(S4)) && rows[0].is_for(Some(X1)) && rows[0].is_for(None));
}

#[test]
fn rows_two_controllers_share_are_saved_once_and_come_back_for_each() {
    let (a, b, c) = (
        row("Left.Sync", 0),
        row("Left.Load", 1),
        row("Left.Play", 2),
    );
    let mut key = row("", 3);
    key.input = Input::Key("A".into());
    let mut set = MappingSet {
        mappings: vec![
            key.clone(),
            of(S4, a.clone()),
            of(S4, b.clone()),
            of(S4, c.clone()),
            of(X1, b.clone()),
            of(X1, row("Left.Sync", 2)),
            of(X1, c.clone()),
            of(f1::NAME, b.clone()),
        ],
        ..MappingSet::default()
    };
    let text = set.to_json().unwrap();
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    let saved = value["mappings"].as_array().unwrap();
    assert_eq!(saved.len(), 5, "an older version runs a shared row once");
    assert_eq!(saved[2]["native"], S4);
    assert_eq!(saved[2]["shared_with"], serde_json::json!([X1, f1::NAME]));
    // An older version reads the fields it knows.
    for row in saved {
        assert!(row["input"].is_object() && row["action"].is_object());
    }
    let (mut back, skipped) = MappingSet::from_json(&text).unwrap();
    assert_eq!(skipped, 0);
    assert_eq!(back.mappings.len(), set.mappings.len());
    assert_eq!(back.mappings[0], key);
    for name in [S4, X1, f1::NAME] {
        assert_eq!(rows_of(&back, name), rows_of(&set, name), "{name}");
    }
    assert_eq!(back.to_json().unwrap(), text, "saved again the same");
    assert!(!back.own_native_rows());
    set.mappings.truncate(4);
    assert!(!set.to_json().unwrap().contains("shared_with"));
}

#[test]
fn an_unreadable_shared_row_is_written_back_as_it_was() {
    let mut value = serde_json::json!({"mappings": [], "midi_inputs": []});
    let later = serde_json::json!({
        "input": {"Hid": "Left.Sync"}, "action": {"action": "OfALaterVersion"},
        "interaction": "Trigger", "native": S4, "shared_with": [X1]
    });
    value["mappings"] = serde_json::json!([later]);
    let (mut set, skipped) = MappingSet::from_json(&value.to_string()).unwrap();
    assert_eq!(skipped, 1);
    set.mappings = vec![of(S4, row("Left.Load", 0)), of(X1, row("Left.Load", 1))];
    let again: serde_json::Value = serde_json::from_str(&set.to_json().unwrap()).unwrap();
    assert_eq!(again["mappings"][2], later);
}

fn drivers() -> [Box<dyn Controller>; 2] {
    let start = |layout| {
        let (tx, _rx) = std::sync::mpsc::channel();
        crate::s4mk3::driver::start_connected(layout, tx, Box::new(|| {})).unwrap()
    };
    [start(&s4mk2::LAYOUT), start(&x1mk2::LAYOUT)]
}

fn press(name: &str) -> InputEvent {
    InputEvent {
        input: Input::Hid(name.into()),
        value: 1.0,
        raw: 0,
        pressed: Some(true),
    }
}

#[test]
fn the_drivers_run_only_their_own_controller_s_rows() {
    let mut layer = row("Left.Load", 0);
    layer.action = Action::Modifier { index: 4 };
    layer.interaction = Interaction::Hold;
    let set = MappingSet {
        mappings: vec![
            of(S4, row("Left.Sync", 0)),
            of(X1, row("Left.Sync", 1)),
            of(X1, layer),
            row("Left.Play", 2),
        ],
        ..MappingSet::default()
    };
    let [mut s4, mut x1] = drivers();
    let keylock = |deck| [(Action::Keylock { deck }, Trigger::Press)];
    assert_eq!(s4.translate(&set, &press("Left.Sync")), keylock(0));
    assert_eq!(x1.translate(&set, &press("Left.Sync")), keylock(1));
    assert_eq!(s4.peek(&set, &press("Left.Sync")), keylock(0));
    assert_eq!(s4.translate(&set, &press("Left.Load")), []);
    for driver in [&mut s4, &mut x1] {
        let out = driver.translate(&set, &press("Left.Play"));
        assert_eq!(out, keylock(2), "a row that names none: every one's");
    }
}
