# Mapping scripts

A script gives one mapping behaviour a plain mapping cannot express: one
button doing different things by state, sequences, curves, a layer that
times out, lights of its own. It is written in Rhai, a small language
close to Rust and JavaScript, in the **Script** column of the control's
mapping panel (learn mode, right-click on a control).

## Writing one

- Type in the box of the Script column. The script is checked as it is
  typed: an error shows under the box with its line. The mapping keeps the
  last text that compiles and is saved at once with the mappings.
- **No script** empties it: the mapping plays as a plain mapping again.
- A mapping with a script plays its input **only through the script**: its
  interaction, invert and the other options of the plain mapping are not
  used. The modifier it waits for still counts: the script runs only in
  that layer.
- The script runs from top to bottom on every event of its input (a press
  and a release are two events) and on each timer it set.

## What a script reads

| Name | What it is |
|---|---|
| `event.value` | The control's value, 0.0 to 1.0 |
| `event.raw` | The raw MIDI byte, 0 to 127 |
| `event.pressed` | `true` pressed, `false` released, `()` for a knob or fader |
| `event.kind` | `"cc"`, `"note"`, `"pitch"`, `"pair"` (a fine and coarse CC pair), `"key"`, `"hid"`, or `"timer"` |
| `event.channel`, `event.number` | The MIDI channel (from 1) and the note or CC number |
| `event.name` | The key or the native control's name |
| `event.port` | The MIDI port it came from (empty for the keyboard) |
| `event.timer` | The timer's name, when `event.kind` is `"timer"` |
| `state` | The script's own map, kept while the app runs (not saved); starts empty |
| `elapsed` | Milliseconds since the app started |
| `shown` | What the controllers are shown: `shown.focus` (the focused deck, from 0), `shown.decks[n]` (`loaded`, `playing`, `synced`, `master`, `reverse`, `keylock`, `looping`, `tempo`, `position`, `duration`, `hotcues`), `shown.channels[n]` (`cue`, `level`, `fader`, `gain`, `filter`, `fx`), `shown.fx[n].on`, `shown.crossfader`, `shown.master`, `shown.quantize`, `shown.snap` |
| `modifier(n)` | The value of modifier Mn of the port (0 released, 7 held) |
| `value(action)` | The action's value as shown, 0.0 to 1.0, or `()` |
| `is_on(action)` | Whether the action shows lit |

## What a script does

| Call | What it does |
|---|---|
| `set(v)`, `set(action, v)` | Sets the mapping's action (or `action`) to `v`, 0.0 to 1.0 |
| `press()`, `press(action)` | Presses it, as a button does |
| `release()`, `release(action)` | Releases it (after a press, for actions that act while held) |
| `step(d)`, `step(action, d)` | Moves it `d` steps, as an encoder does |
| `reset()`, `reset(action)` | Sets it back to its default |
| `set_modifier(n, v)` | Sets modifier Mn of the port: `true`, `false` or 0 to 7 |
| `midi_out(status, data1, data2)`, `midi_out([bytes])` | Sends MIDI to the controller's output port of the same name (lights, screens) |
| `after(ms, name)` | Runs the script again in `ms` milliseconds, with `event.kind == "timer"`; the same name again sets the timer anew |
| `cancel(name)` | Cancels that timer |
| `log(text)`, `print(text)` | Writes a line to the app's log |

An action is written as the mappings file writes it: its name alone for
those without fields (`"Crossfader"`), or a map with its name and fields,
decks and channels counted from 0 (`#{ action: "PlayPause", deck: 0 }` is
deck A's play). The mapping's own action, used when none is given, is on
the deck it plays now (a mapping that follows the focused deck acts on the
focused deck).

## Limits

A script runs on the interface thread, never on the audio thread: what it
sends goes the way a mapping's actions go. So that a script cannot stall
the screen, each run has:

- a budget of 10,000 operations,
- 16 function calls inside one another, expressions 48 deep (32 inside a
  function),
- strings of 1,024 characters, arrays and maps of 256 entries, 64
  variables, a state of about 16 KB,
- 32 actions per event and 8 timers waiting, each up to 60 seconds.

MIDI out is limited to 200 messages a second and log lines to 10 a second;
more are dropped. A script that fails or goes past a limit is turned off
until the app restarts or the script is edited: a message says so, and the
mapping panel shows the error. A script reaches nothing outside: no files,
network, settings, library or other scripts.

## Examples

### Invert a knob

```rhai
// The knob turned up sets its control down, and the other way round.
set(1.0 - event.value);
```

### A button that toggles two actions

```rhai
// Each press sends the next of two actions: deck A's play, then deck B's.
if event.pressed == true {
    state.second = state.second != true;
    if state.second {
        press(#{ action: "PlayPause", deck: 0 });
    } else {
        press(#{ action: "PlayPause", deck: 1 });
    }
}
```

### A shift-style layer with a timer

```rhai
// Holds modifier M1 while the button is down. A short tap keeps M1 on
// for two seconds instead, so the next control can be reached with the
// same hand; the timer lets it go.
if event.kind == "timer" {
    set_modifier(1, 0);
} else if event.pressed == true {
    state.down_at = elapsed;
    cancel("release");
    set_modifier(1, 7);
} else if event.pressed == false {
    if elapsed - (state.down_at ?? 0) < 250 {
        after(2000, "release");
    } else {
        set_modifier(1, 0);
    }
}
```

The examples are run by the tests (`crates/control/src/script/tests.rs`)
exactly as written here.

## Saved files

The script is saved in its mapping, in the mappings file, as a `script`
field (left out when there is none). Files from before scripts read as
before. A build from before scripts reads a mapping with a script as a
plain mapping and drops the script when it saves.
