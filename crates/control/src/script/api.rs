//! What a script sees: the engine with its limits, the functions it may
//! call and the values it reads (`event`, `shown`).

use std::cell::RefCell;
use std::rc::Rc;

use rhai::{Array, Dynamic, Engine, EvalAltResult, FLOAT, INT, ImmutableString, Map, Position};

use super::{Cause, Limits, Shared};
use crate::feedback::Feedback;
use crate::modifier::{COUNT, MAX};
use crate::output::{self, OutValue};
use crate::{Action, Input, MidiKind, Trigger};

type Res<T> = Result<T, Box<EvalAltResult>>;
type Cell = Rc<RefCell<Shared>>;

fn fail<T>(message: impl Into<String>) -> Res<T> {
    Err(Box::new(EvalAltResult::ErrorRuntime(
        Dynamic::from(message.into()),
        Position::NONE,
    )))
}

fn too_large<T>(what: &str) -> Res<T> {
    Err(Box::new(EvalAltResult::ErrorDataTooLarge(
        what.to_owned(),
        Position::NONE,
    )))
}

/// The engine scripts run in: the standard language, nothing outside it
/// but the functions below, and the limits.
pub(super) fn engine(shared: &Cell, limits: &Limits) -> Engine {
    let mut e = Engine::new();
    e.set_max_operations(limits.operations)
        .set_max_call_levels(limits.call_levels)
        .set_max_expr_depths(limits.expr_depth, limits.function_expr_depth)
        .set_max_string_size(limits.string_size)
        .set_max_array_size(limits.array_size)
        .set_max_map_size(limits.map_size)
        .set_max_variables(limits.variables)
        .set_strict_variables(true);
    e.disable_symbol("eval");
    let s = shared.clone();
    e.on_print(move |text| log_line(&s, text));
    let s = shared.clone();
    e.on_debug(move |text, _, _| log_line(&s, text));
    register_actions(&mut e, shared);
    register_state(&mut e, shared);
    register_outputs(&mut e, shared);
    e
}

/// A number, whole or not.
fn number(v: &Dynamic) -> Res<f64> {
    if let Ok(f) = v.as_float() {
        return Ok(f);
    }
    match v.as_int() {
        Ok(i) => Ok(i as f64),
        Err(_) => fail(format!("a number is needed, not {}", v.type_name())),
    }
}

/// A value from 0 to 1.
fn unit(v: &Dynamic) -> Res<f32> {
    let n = number(v)?;
    if n.is_nan() {
        return fail("the value is not a number");
    }
    Ok(n.clamp(0.0, 1.0) as f32)
}

/// A script's value as JSON, to read an action from.
fn to_json(v: &Dynamic) -> Res<serde_json::Value> {
    use serde_json::Value;
    if v.is_unit() {
        return Ok(Value::Null);
    }
    if let Ok(b) = v.as_bool() {
        return Ok(Value::Bool(b));
    }
    if let Ok(i) = v.as_int() {
        return Ok(Value::from(i));
    }
    if let Ok(f) = v.as_float() {
        return Ok(serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number));
    }
    if let Some(s) = v.read_lock::<ImmutableString>() {
        return Ok(Value::String(s.to_string()));
    }
    if let Some(list) = v.read_lock::<Array>() {
        return list
            .iter()
            .map(to_json)
            .collect::<Res<Vec<_>>>()
            .map(Value::Array);
    }
    if let Some(map) = v.read_lock::<Map>() {
        let mut object = serde_json::Map::new();
        for (k, v) in map.iter() {
            object.insert(k.to_string(), to_json(v)?);
        }
        return Ok(Value::Object(object));
    }
    fail(format!("{} cannot be part of an action", v.type_name()))
}

/// The action `v` names: its name alone (`"Crossfader"`), or a map with
/// its name and fields (`#{ action: "PlayPause", deck: 0 }`), as the
/// mappings file writes it.
pub(super) fn action_of(v: &Dynamic) -> Res<Action> {
    let json = if let Some(name) = v.read_lock::<ImmutableString>() {
        serde_json::json!({ "action": name.as_str() })
    } else if v.is_map() {
        to_json(v)?
    } else {
        return fail(
            "an action is a name or a map, for example #{ action: \"PlayPause\", deck: 0 }",
        );
    };
    match serde_json::from_value::<Action>(json.clone()) {
        Ok(a) => Ok(a),
        Err(e) => fail(format!("not an action: {json} ({e})")),
    }
}

fn own(shared: &Cell) -> Res<Action> {
    match shared.borrow().own {
        Some(a) => Ok(a),
        None => fail("no mapping is running"),
    }
}

fn push(shared: &Cell, action: Action, t: Trigger) -> Res<()> {
    if matches!(action, Action::Modifier { .. }) {
        return fail("a modifier is set with set_modifier");
    }
    if !crate::screen_learn::mappable(action) {
        return fail(format!("{} is only shown on a controller", action.label()));
    }
    let mut s = shared.borrow_mut();
    if s.out.triggers.len() >= s.limits.actions {
        return too_large("Number of actions in one event");
    }
    s.out.triggers.push((action, t));
    Ok(())
}

/// `set`, `press`, `release`, `step` and `reset`: on the mapping's own
/// action, or on the action given first.
fn register_actions(e: &mut Engine, shared: &Cell) {
    let s = shared.clone();
    e.register_fn("set", move |v: Dynamic| -> Res<()> {
        push(&s, own(&s)?, Trigger::Set(unit(&v)?))
    });
    let s = shared.clone();
    e.register_fn("set", move |a: Dynamic, v: Dynamic| -> Res<()> {
        push(&s, action_of(&a)?, Trigger::Set(unit(&v)?))
    });
    let s = shared.clone();
    e.register_fn("step", move |v: Dynamic| -> Res<()> {
        push(&s, own(&s)?, Trigger::Delta(number(&v)? as f32))
    });
    let s = shared.clone();
    e.register_fn("step", move |a: Dynamic, v: Dynamic| -> Res<()> {
        push(&s, action_of(&a)?, Trigger::Delta(number(&v)? as f32))
    });
    for (name, t) in [
        ("press", Trigger::Press),
        ("release", Trigger::Release),
        ("reset", Trigger::Reset),
    ] {
        let s = shared.clone();
        e.register_fn(name, move || -> Res<()> { push(&s, own(&s)?, t) });
        let s = shared.clone();
        e.register_fn(name, move |a: Dynamic| -> Res<()> {
            push(&s, action_of(&a)?, t)
        });
    }
}

/// The modifier from its number as shown (M1 is 1).
fn modifier_index(n: INT) -> Res<usize> {
    match usize::try_from(n) {
        Ok(n) if (1..=COUNT).contains(&n) => Ok(n - 1),
        _ => fail(format!("modifiers go from 1 to {COUNT}, not {n}")),
    }
}

/// `modifier`, `set_modifier`, `value` and `is_on`: the layer and what
/// the controllers are shown.
fn register_state(e: &mut Engine, shared: &Cell) {
    let s = shared.clone();
    e.register_fn("modifier", move |n: INT| -> Res<INT> {
        let i = modifier_index(n)?;
        Ok(INT::from(s.borrow().modifiers.0[i]))
    });
    let s = shared.clone();
    e.register_fn("set_modifier", move |n: INT, v: Dynamic| -> Res<()> {
        let i = modifier_index(n)?;
        let value = if let Ok(held) = v.as_bool() {
            if held { MAX } else { 0 }
        } else {
            match v.as_int().ok().and_then(|v| u8::try_from(v).ok()) {
                Some(v) if v <= MAX => v,
                _ => return fail(format!("a modifier is true, false or 0 to {MAX}")),
            }
        };
        let mut s = s.borrow_mut();
        s.modifiers.0[i] = value;
        s.out.modifiers.push((i, value));
        Ok(())
    });
    let s = shared.clone();
    e.register_fn("value", move |a: Dynamic| -> Res<Dynamic> {
        let action = action_of(&a)?;
        Ok(output::position(action, &s.borrow().shown)
            .map_or(Dynamic::UNIT, |v| Dynamic::from(FLOAT::from(v))))
    });
    let s = shared.clone();
    e.register_fn("is_on", move |a: Dynamic| -> Res<bool> {
        let action = action_of(&a)?;
        let s = s.borrow();
        Ok(match output::value(action, &s.shown, &s.modifiers) {
            Some(OutValue::OnOff(on) | OutValue::Pulse(on)) => on,
            Some(OutValue::Number { value, min, .. }) => value > min,
            None => false,
        })
    });
}

fn log_line(shared: &Cell, text: &str) {
    let mut s = shared.borrow_mut();
    if s.out.logs.len() < s.limits.logs_per_second as usize {
        let line: String = text.chars().take(s.limits.log_chars).collect();
        s.out.logs.push(line);
    }
}

fn send_midi(shared: &Cell, bytes: &[INT]) -> Res<()> {
    let mut s = shared.borrow_mut();
    if bytes.is_empty() || bytes.len() > s.limits.midi_bytes {
        return fail(format!(
            "a MIDI message has 1 to {} bytes",
            s.limits.midi_bytes
        ));
    }
    let message: Option<Vec<u8>> = bytes.iter().map(|&b| u8::try_from(b).ok()).collect();
    let Some(message) = message.filter(|m| m[0] >= 0x80) else {
        return fail("a MIDI message starts with a status byte (128 to 255), then bytes up to 255");
    };
    if s.out.midi.len() < s.limits.midi_per_second as usize {
        s.out.midi.push(message);
    }
    Ok(())
}

/// `midi_out`, `after`, `cancel` and `log`.
fn register_outputs(e: &mut Engine, shared: &Cell) {
    let s = shared.clone();
    e.register_fn("midi_out", move |a: INT, b: INT, c: INT| -> Res<()> {
        send_midi(&s, &[a, b, c])
    });
    let s = shared.clone();
    e.register_fn("midi_out", move |bytes: Array| -> Res<()> {
        let bytes: Option<Vec<INT>> = bytes.iter().map(|b| b.as_int().ok()).collect();
        match bytes {
            Some(bytes) => send_midi(&s, &bytes),
            None => fail("MIDI bytes are whole numbers"),
        }
    });
    let s = shared.clone();
    e.register_fn("after", move |ms: INT, name: ImmutableString| -> Res<()> {
        let mut s = s.borrow_mut();
        let longest = s.limits.timer_ms;
        match u64::try_from(ms) {
            Ok(ms) if (1..=longest).contains(&ms) => {
                s.out.timers.push((ms, name.to_string()));
                Ok(())
            }
            _ => fail(format!("a timer waits 1 to {longest} ms, not {ms}")),
        }
    });
    let s = shared.clone();
    e.register_fn("cancel", move |name: ImmutableString| {
        s.borrow_mut().out.cancels.push(name.to_string());
    });
    let s = shared.clone();
    e.register_fn("log", move |text: Dynamic| log_line(&s, &text.to_string()));
}

fn int(v: impl Into<i64>) -> Dynamic {
    Dynamic::from(INT::from(v.into()))
}

fn float(v: impl Into<f64>) -> Dynamic {
    Dynamic::from(FLOAT::from(v.into()))
}

/// What a script reads as `event`.
pub(super) fn event_map(cause: &Cause, port: Option<&str>) -> Map {
    let mut m = Map::new();
    let mut put = |k: &str, v: Dynamic| {
        m.insert(k.into(), v);
    };
    put("port", Dynamic::from(port.unwrap_or_default().to_owned()));
    match cause {
        Cause::Timer(name) => {
            put("kind", Dynamic::from("timer".to_owned()));
            put("timer", Dynamic::from(name.clone()));
            put("value", float(0.0));
            put("raw", int(0));
            put("pressed", Dynamic::UNIT);
            put("channel", int(0));
            put("number", int(0));
            put("name", Dynamic::from(String::new()));
        }
        Cause::Input(e) => {
            let (kind, channel, number, name) = match &e.input {
                Input::Midi {
                    channel,
                    kind,
                    number,
                } => (
                    match kind {
                        MidiKind::Note => "note",
                        MidiKind::Cc => "cc",
                        MidiKind::PitchBend => "pitch",
                    },
                    i64::from(*channel) + 1,
                    i64::from(*number),
                    String::new(),
                ),
                Input::MidiPair { msb, .. } => (
                    "pair",
                    i64::from(msb.channel) + 1,
                    i64::from(msb.number),
                    String::new(),
                ),
                Input::Key(k) => ("key", 0, 0, k.clone()),
                Input::Hid(h) => ("hid", 0, 0, h.clone()),
            };
            put("kind", Dynamic::from(kind.to_owned()));
            put("timer", Dynamic::from(String::new()));
            put("value", float(e.value));
            put("raw", int(e.raw));
            put("pressed", e.pressed.map_or(Dynamic::UNIT, Dynamic::from));
            put("channel", int(channel));
            put("number", int(number));
            put("name", Dynamic::from(name));
        }
    }
    m
}

fn map_of(entries: Vec<(&str, Dynamic)>) -> Dynamic {
    Dynamic::from_map(entries.into_iter().map(|(k, v)| (k.into(), v)).collect())
}

fn list<T>(items: &[T], each: impl Fn(&T) -> Dynamic) -> Dynamic {
    Dynamic::from_array(items.iter().map(each).collect())
}

/// What a script reads as `shown`: the decks, channels and FX units as
/// the controllers are shown them.
pub(super) fn shown_map(f: &Feedback) -> Map {
    let decks = list(&f.decks, |d| {
        map_of(vec![
            ("loaded", Dynamic::from(d.loaded)),
            ("playing", Dynamic::from(d.playing)),
            ("synced", Dynamic::from(d.synced)),
            ("master", Dynamic::from(d.master)),
            ("reverse", Dynamic::from(d.reverse)),
            ("keylock", Dynamic::from(d.keylock)),
            ("looping", Dynamic::from(d.loop_active)),
            ("tempo", float(d.tempo)),
            ("position", float(d.position_s)),
            ("duration", float(d.duration_s)),
            (
                "hotcues",
                list(&d.hotcues, |h| {
                    Dynamic::from(*h != crate::feedback::HotcueKind::Empty)
                }),
            ),
        ])
    });
    let channels = (0..f.channels.len())
        .map(|c| {
            let ch = &f.channels[c];
            map_of(vec![
                ("cue", Dynamic::from(ch.cue)),
                ("level", float(ch.level)),
                ("fader", float(f.knobs.fader[c])),
                ("gain", float(f.knobs.gain[c])),
                ("filter", float(f.knobs.filter[c])),
                ("fx", list(&ch.fx_assign, |on| Dynamic::from(*on))),
            ])
        })
        .collect::<Array>();
    let fx = list(&f.fx, |u| map_of(vec![("on", Dynamic::from(u.on))]));
    let mut m = Map::new();
    for (k, v) in [
        ("focus", int(i64::try_from(f.focus).unwrap_or(0))),
        ("quantize", Dynamic::from(f.quantize)),
        ("snap", Dynamic::from(f.snap)),
        ("crossfader", float(f.knobs.crossfader)),
        ("master", float(f.knobs.master)),
        ("decks", decks),
        ("channels", Dynamic::from_array(channels)),
        ("fx", fx),
    ] {
        m.insert(k.into(), v);
    }
    m
}

/// Roughly how much memory `v` holds, in bytes.
pub(super) fn size_of(v: &Dynamic) -> usize {
    const CELL: usize = 16;
    if let Some(s) = v.read_lock::<ImmutableString>() {
        return CELL + s.len();
    }
    if let Some(list) = v.read_lock::<Array>() {
        return CELL + list.iter().map(size_of).sum::<usize>();
    }
    if let Some(map) = v.read_lock::<Map>() {
        return CELL + map.iter().map(|(k, v)| k.len() + size_of(v)).sum::<usize>();
    }
    if let Some(blob) = v.read_lock::<rhai::Blob>() {
        return CELL + blob.len();
    }
    CELL
}
