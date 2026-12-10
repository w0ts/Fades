use super::*;
use crate::modifier::MAX;
use crate::{Interaction, MappingSet, MidiKind};

fn cc(number: u8) -> Input {
    Input::Midi {
        channel: 1,
        kind: MidiKind::Cc,
        number,
    }
}

fn note(number: u8) -> Input {
    Input::Midi {
        channel: 0,
        kind: MidiKind::Note,
        number,
    }
}

fn moved(input: Input, value: f32) -> InputEvent {
    InputEvent {
        input,
        value,
        raw: (value * 127.0).round() as u8,
        pressed: None,
    }
}

fn pressed(input: Input, down: bool) -> InputEvent {
    InputEvent {
        input,
        value: if down { 1.0 } else { 0.0 },
        raw: if down { 127 } else { 0 },
        pressed: Some(down),
    }
}

fn scripted(input: Input, action: Action, source: &str) -> Mapping {
    Mapping {
        script: source.to_owned(),
        ..Mapping::new(input, action, action.default_interaction())
    }
}

/// Runs `m`'s script for `cause` at `now_ms`, with the modifiers `held`
/// and what the controllers are shown `shown`.
fn run_with(
    host: &mut Host,
    m: &Mapping,
    cause: &Cause,
    now_ms: u64,
    held: Modifiers,
    shown: &Feedback,
) -> Run {
    let ctx = Context {
        port: Some("Box"),
        modifiers: held,
        shown,
        now_ms,
    };
    host.run(m, m.action, cause, &ctx)
}

fn run(host: &mut Host, m: &Mapping, event: InputEvent, now_ms: u64) -> Run {
    run_with(
        host,
        m,
        &Cause::Input(event),
        now_ms,
        Modifiers::default(),
        &Feedback::default(),
    )
}

fn done(r: Run) -> Output {
    match r {
        Run::Done(out) => out,
        other => panic!("the script did not run: {other:?}"),
    }
}

fn failed(r: Run) -> ScriptError {
    match r {
        Run::Failed(e) => e,
        other => panic!("the script did not fail: {other:?}"),
    }
}

fn example(name: &str) -> &'static str {
    EXAMPLES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, s)| *s)
        .expect("an example")
}

#[test]
fn the_invert_example_sets_the_knob_upside_down() {
    let volume = Action::Volume { channel: 0 };
    let m = scripted(cc(7), volume, example("Invert a knob"));
    let mut host = Host::default();
    assert_eq!(host.check(&m.script), Ok(()));
    let out = done(run(&mut host, &m, moved(cc(7), 0.25), 0));
    assert_eq!(out.triggers, [(volume, Trigger::Set(0.75))]);
    let out = done(run(&mut host, &m, moved(cc(7), 1.0), 1));
    assert_eq!(out.triggers, [(volume, Trigger::Set(0.0))]);
}

#[test]
fn the_toggle_example_sends_one_action_then_the_other() {
    let m = scripted(
        note(4),
        Action::PlayPause { deck: 0 },
        example("A button that toggles two actions"),
    );
    let mut host = Host::default();
    let mut sent = Vec::new();
    for at in 0..3 {
        let out = done(run(&mut host, &m, pressed(note(4), true), at * 10));
        sent.extend(out.triggers);
        let out = done(run(&mut host, &m, pressed(note(4), false), at * 10 + 5));
        assert!(out.triggers.is_empty(), "nothing on the release");
    }
    assert_eq!(
        sent,
        [
            (Action::PlayPause { deck: 0 }, Trigger::Press),
            (Action::PlayPause { deck: 1 }, Trigger::Press),
            (Action::PlayPause { deck: 0 }, Trigger::Press),
        ]
    );
}

#[test]
fn the_shift_example_holds_a_layer_and_a_tap_keeps_it_on_a_timer() {
    let m = scripted(
        note(1),
        Action::Modifier { index: 0 },
        example("A shift-style layer with a timer"),
    );
    let mut host = Host::default();
    // Held long: M1 while held, released with the button.
    let out = done(run(&mut host, &m, pressed(note(1), true), 1_000));
    assert_eq!(out.modifiers, [(0, MAX)]);
    let out = done(run(&mut host, &m, pressed(note(1), false), 1_800));
    assert_eq!(out.modifiers, [(0, 0)]);
    assert_eq!(host.next_due(), None);
    // A tap: M1 stays on, a timer lets it go two seconds later.
    done(run(&mut host, &m, pressed(note(1), true), 5_000));
    let out = done(run(&mut host, &m, pressed(note(1), false), 5_100));
    assert!(out.modifiers.is_empty(), "still held");
    assert_eq!(out.timers, [(2_000, "release".to_owned())]);
    assert_eq!(host.next_due(), Some(7_100));
    assert!(host.due(7_000).is_empty(), "not yet");
    let due = host.due(7_100);
    assert_eq!(due, [(ScriptKey::of(&m), "release".to_owned())]);
    assert!(host.due(9_000).is_empty(), "once");
    let out = done(run_with(
        &mut host,
        &m,
        &Cause::Timer("release".to_owned()),
        7_100,
        Modifiers::default(),
        &Feedback::default(),
    ));
    assert_eq!(out.modifiers, [(0, 0)]);
    // A press before the timer cancels it.
    done(run(&mut host, &m, pressed(note(1), true), 10_000));
    done(run(&mut host, &m, pressed(note(1), false), 10_100));
    assert!(host.next_due().is_some());
    done(run(&mut host, &m, pressed(note(1), true), 10_500));
    assert_eq!(host.next_due(), None, "cancelled");
}

#[test]
fn the_guide_shows_the_examples_as_they_are() {
    let guide = include_str!("../../../../docs/midi-learn/scripting.md");
    for (name, source) in EXAMPLES {
        assert!(guide.contains(name), "{name} is not in the guide");
        assert!(
            guide.contains(source.trim_end()),
            "the guide's {name} is not the one tested"
        );
    }
}

#[test]
fn errors_say_their_line_as_typed() {
    let host = Host::default();
    assert_eq!(host.check(""), Ok(()));
    assert_eq!(host.check("  \n"), Ok(()));
    let e = host.check("set(0.5);\nlet x = ;\n").unwrap_err();
    assert_eq!((e.kind, e.line), (ErrorKind::Syntax, Some(2)));
    assert!(e.to_string().starts_with("line 2: "), "{e}");
    // A name mistyped is found before it runs.
    let e = host.check("set(evnt.value);").unwrap_err();
    assert_eq!(e.line, Some(1));
    assert!(e.message.contains("evnt"), "{}", e.message);
    // Nothing reaches files or other scripts.
    assert!(host.check("import \"lib\" as lib;").is_err());
    assert!(host.check("eval(\"set(1.0)\");").is_err());
}

#[test]
fn a_script_that_fails_is_turned_off_for_the_session() {
    let volume = Action::Volume { channel: 0 };
    let m = scripted(cc(7), volume, "set(event.value);\nthrow \"broken\";");
    let mut host = Host::default();
    let e = failed(run(&mut host, &m, moved(cc(7), 0.5), 0));
    assert_eq!((e.kind, e.line), (ErrorKind::Runtime, Some(2)));
    assert!(e.message.contains("broken"), "{}", e.message);
    assert_eq!(host.error(&m), Some(&e));
    assert_eq!(run(&mut host, &m, moved(cc(7), 0.5), 1), Run::Off);
    // Edited, it is another script and gets another go.
    let fixed = Mapping {
        script: "set(event.value);".to_owned(),
        ..m.clone()
    };
    assert_eq!(host.error(&fixed), None);
    let out = done(run(&mut host, &fixed, moved(cc(7), 0.5), 2));
    assert_eq!(out.triggers.len(), 1);
    host.retain(std::slice::from_ref(&fixed));
    assert_eq!(host.error(&m), None, "the old one is forgotten");
    // One that does not compile fails on its first event.
    let broken = scripted(cc(8), volume, "set(");
    assert_eq!(
        failed(run(&mut host, &broken, moved(cc(8), 0.5), 3)).kind,
        ErrorKind::Syntax
    );
    assert_eq!(run(&mut host, &broken, moved(cc(8), 0.5), 4), Run::Off);
}

#[test]
fn the_limits_stop_loops_recursion_and_memory() {
    let volume = Action::Volume { channel: 0 };
    let cases = [
        ("loop { }", "Too many operations"),
        ("fn deep(n) { deep(n + 1) } deep(0);", "Stack overflow"),
        ("let s = \"x\"; loop { s += s; }", "too large"),
        ("let a = []; loop { a.push(1); }", "too large"),
        (
            "for i in 0..200 { state[`k${i}`] = \"0123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789\"; }",
            "state over",
        ),
        ("for i in 0..100 { set(0.5); }", "too large"),
    ];
    for (source, says) in cases {
        let m = scripted(cc(7), volume, source);
        let mut host = Host::default();
        let e = failed(run(&mut host, &m, moved(cc(7), 0.5), 0));
        assert_eq!(e.kind, ErrorKind::Limit, "{source}: {e}");
        assert!(e.message.contains(says), "{source}: {e}");
        assert_eq!(run(&mut host, &m, moved(cc(7), 0.5), 1), Run::Off);
    }
}

#[test]
fn a_script_reads_the_event_its_layer_and_what_is_shown() {
    let m = scripted(
        cc(9),
        Action::Volume { channel: 2 },
        "if event.kind == \"cc\" && event.channel == 2 && event.number == 9 \
            && event.port == \"Box\" && event.pressed == () && event.raw == 64 { set(1.0); }\n\
         if modifier(2) == 7 { press(\"Crossfader\"); }\n\
         if shown.decks[1].playing && is_on(#{ action: \"PlayPause\", deck: 1 }) { press(#{ action: \"Sync\", deck: 1 }); }\n\
         let v = value(#{ action: \"Volume\", channel: 0 });\n\
         if v != () && v > 0.7 { reset(#{ action: \"Gain\", channel: 0 }); }\n\
         step(-2);\n",
    );
    let mut host = Host::default();
    let mut held = Modifiers::default();
    held.0[1] = MAX;
    let mut shown = Feedback::default();
    shown.decks[1].playing = true;
    shown.knobs.fader[0] = 0.8;
    let event = InputEvent {
        input: cc(9),
        value: 64.0 / 127.0,
        raw: 64,
        pressed: None,
    };
    let out = done(run_with(
        &mut host,
        &m,
        &Cause::Input(event),
        0,
        held,
        &shown,
    ));
    assert_eq!(
        out.triggers,
        [
            (Action::Volume { channel: 2 }, Trigger::Set(1.0)),
            (Action::Crossfader, Trigger::Press),
            (Action::Sync { deck: 1 }, Trigger::Press),
            (Action::Gain { channel: 0 }, Trigger::Reset),
            (Action::Volume { channel: 2 }, Trigger::Delta(-2.0)),
        ]
    );
}

#[test]
fn bad_actions_and_values_are_errors() {
    let volume = Action::Volume { channel: 0 };
    for (source, says) in [
        ("press(\"NoSuchAction\");", "not an action"),
        ("press(42);", "an action is"),
        ("set(\"loud\");", "a number"),
        (
            "press(#{ action: \"Modifier\", index: 0 });",
            "set_modifier",
        ),
        (
            "press(#{ action: \"ChannelLevel\", channel: 0 });",
            "only shown",
        ),
        ("set_modifier(9, true);", "modifiers go from 1"),
        ("set_modifier(1, 12);", "0 to 7"),
        ("after(0, \"t\");", "a timer waits"),
        ("midi_out(12, 1, 2);", "status byte"),
    ] {
        let m = scripted(cc(7), volume, source);
        let mut host = Host::default();
        let e = failed(run(&mut host, &m, moved(cc(7), 0.5), 0));
        assert_eq!(e.kind, ErrorKind::Runtime, "{source}");
        assert!(e.message.contains(says), "{source}: {e}");
    }
}

#[test]
fn midi_out_and_log_lines_are_rate_limited() {
    let limits = Limits {
        midi_per_second: 5,
        logs_per_second: 3,
        ..Limits::default()
    };
    let m = scripted(
        cc(7),
        Action::Volume { channel: 0 },
        "midi_out(0xB0, 7, event.raw); midi_out([0x90, 1, 127]); midi_out(0x80, 1, 0);\n\
         log(`moved to ${event.raw}`); print(\"printed\");",
    );
    let mut host = Host::new(limits);
    let out = done(run(&mut host, &m, moved(cc(7), 0.0), 0));
    assert_eq!(
        out.midi,
        [vec![0xB0, 7, 0], vec![0x90, 1, 127], vec![0x80, 1, 0]]
    );
    assert_eq!(out.logs, ["moved to 0", "printed"]);
    let out = done(run(&mut host, &m, moved(cc(7), 1.0), 500));
    assert_eq!(out.midi.len(), 2, "5 a second");
    assert_eq!(out.logs, ["moved to 127"], "3 a second");
    let out = done(run(&mut host, &m, moved(cc(7), 1.0), 1_000));
    assert_eq!((out.midi.len(), out.logs.len()), (3, 2), "a new second");
}

#[test]
fn timers_are_capped_and_renamed_ones_replace() {
    let m = scripted(
        cc(7),
        Action::Volume { channel: 0 },
        "after(100, \"a\"); after(300, \"a\"); after(200, \"b\");",
    );
    let mut host = Host::default();
    done(run(&mut host, &m, moved(cc(7), 0.0), 0));
    assert_eq!(
        host.next_due(),
        Some(200),
        "the second \"a\" replaced the first"
    );
    let due: Vec<String> = host.due(1_000).into_iter().map(|(_, n)| n).collect();
    assert_eq!(due, ["b", "a"]);
    let many = scripted(
        cc(8),
        Action::Volume { channel: 0 },
        "for i in 0..20 { after(100, `t${i}`); }",
    );
    let e = failed(run(&mut host, &many, moved(cc(8), 0.0), 0));
    assert_eq!(e.kind, ErrorKind::Limit);
    assert_eq!(host.next_due(), None, "a script turned off keeps no timer");
}

#[test]
fn the_state_lasts_from_one_event_to_the_next() {
    let m = scripted(
        cc(7),
        Action::Volume { channel: 0 },
        "state.n = (state.n ?? 0) + 1; set(state.n / 10.0);",
    );
    let mut host = Host::default();
    for n in 1..=3_u8 {
        let out = done(run(&mut host, &m, moved(cc(7), 0.0), u64::from(n)));
        assert_eq!(out.triggers[0].1, Trigger::Set(f32::from(n) / 10.0));
    }
}

#[test]
fn a_mapping_with_a_script_plays_through_it_not_as_a_plain_mapping() {
    let volume = Action::Volume { channel: 0 };
    let shift = crate::modifier::Condition {
        modifier: 0,
        value: MAX,
    };
    let mut layered = scripted(cc(7), Action::Gain { channel: 0 }, "set(0.1);");
    layered.gate.conditions = vec![shift];
    let set = MappingSet {
        mappings: vec![
            scripted(cc(7), volume, "set(1.0 - event.value);"),
            Mapping::new(cc(7), Action::CueVolume, Interaction::Direct),
            layered,
        ],
        ..MappingSet::default()
    };
    let mut source = crate::relative::Source::for_port("Box");
    let event = moved(cc(7), 0.25);
    let shown = Feedback::default();
    let triggers = set.map_source(&event, &mut source, &shown, &|_| None);
    assert_eq!(
        triggers,
        [(Action::CueVolume, Trigger::Set(0.25))],
        "the plain mapping alone"
    );
    assert_eq!(
        source.take_scripted(),
        [(0, event.clone())],
        "not the SHIFT layer"
    );
    assert!(source.take_scripted().is_empty(), "taken once");
    source.modifiers.0[0] = MAX;
    set.map_source(&event, &mut source, &shown, &|_| None);
    let runs: Vec<usize> = source.take_scripted().into_iter().map(|(i, _)| i).collect();
    assert_eq!(runs, [0, 2]);
    // A native controller's event: its scripts in every layer that holds
    // with no modifier.
    assert_eq!(set.scripted(&event, Some("Box"), &shown), [0]);
}

#[test]
fn the_script_is_saved_in_the_mapping_and_old_files_read_without_it() {
    let m = scripted(
        cc(7),
        Action::Volume { channel: 0 },
        "set(1.0 - event.value);",
    );
    let set = MappingSet {
        mappings: vec![
            m.clone(),
            Mapping::new(cc(8), Action::Crossfader, Interaction::Direct),
        ],
        ..MappingSet::default()
    };
    let json = set.to_json().expect("saved");
    assert_eq!(
        json.matches("\"script\"").count(),
        1,
        "only where there is one"
    );
    let (back, skipped) = MappingSet::from_json(&json).expect("read");
    assert_eq!(
        (back.mappings[0].script.as_str(), skipped),
        (m.script.as_str(), 0)
    );
    let old = r#"{"mappings":[{"input":{"Midi":{"channel":1,"kind":"Cc","number":7}},"action":{"action":"Volume","channel":0},"interaction":"Direct"}]}"#;
    let (old, skipped) = MappingSet::from_json(old).expect("an old file reads");
    assert_eq!((old.mappings[0].script.as_str(), skipped), ("", 0));
}
