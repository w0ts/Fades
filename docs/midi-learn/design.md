# MIDI learn from the interface

Click a button, knob or fader on screen, move a control on the controller:
it is mapped. This page describes learn mode and mapping scripts as
built. How to write a script: [scripting.md](scripting.md).

## Learn mode

- **On and off**: the LEARN switch in the app's bar, DONE in learn mode's
  own bar, or Esc.
- **Look**: the whole interface turns black and white (every shape painted
  in the frame loses its colour, `learn_mode::grey`). Every control that can
  be mapped gets an outline: a light grey line when nothing drives it,
  yellow with a yellow tint when a controller drives it, a thick white
  outline while it waits for the controller. A bar at the bottom says what
  to do next.
- **Learning**: a click arms a control; the next control moved on any
  controller drives it (`fades_control::screen_learn::Session`). Clicking
  the armed control again lets it go. Esc lets an armed control go; Esc
  while nothing is armed leaves learn mode. While a control is armed every
  controller event belongs to the learn and plays nothing, except the
  controls that change the modifier layer (SHIFT) and the keyboard's Esc.
- **What is learned**: the same rules as Learn in the Controller Manager
  (`fades_control::Learn`): a CC moved on a knob or fader sets it, a fine
  and coarse CC pair is found, a button maps on its press with the action's
  own interaction. The mapping keeps the MIDI port it came from and its
  device in the controller list; the controller's mapping list stops being
  the stock one. The control moved does only this from then on in that
  port and layer: its earlier mappings there go (`screen_learn::assign`).
- **Modifiers**: the picker in the bar chooses the layer the next learned
  mapping plays in: *as held* (default: the modifiers the controller holds
  when its control moves, so holding SHIFT while moving a knob learns the
  SHIFT layer), *no modifier* (every layer), or one modifier held.
- **Hover** shows what drives a control: each mapping's input, interaction,
  layer and whether it is inverted.
- **Right-click** opens the control's mapping panel, in the columns of the
  app's right-click panels: the controller inputs that drive it (pick one to
  edit, Learn another, Remove), the interaction, the modifier and whether it
  is held, Invert, and beside them the **Script** column: No script, a box
  the mapping's script is typed in, checked as it is typed (the error and
  its line under the box; the mapping keeps the last text that compiles,
  saved at once), and why the script was turned off, if it was.
- **What can be mapped**: the views name their controls as they draw them
  (`learn_mode::tag`). Named so far: on each deck PLAY (both places), CUE,
  CUP, REV, the loop sizes, IN, OUT, the loop switch, the hot cue pads,
  SYNC, MASTER, the tempo fader and keylock (key readout and padlock); on the
  mixer each channel's fader, GAIN, EQ bands, filter / FX knob, KEY, headphone
  cue and crossfader side, the crossfader and MAIN, the FX routing grid
  (one control per unit), the lamps beside the knobs (EQ kill, filter / FX
  on, keylock) and the stem knobs or faders with their mutes; on each FX
  unit ON, DRY/WET, the three knobs or amounts and their buttons; each
  deck's stem controls (name / mute, volume, filter on, filter, FX on, FX
  amount); on a sample deck SYNC, MASTER, Q and the quantize list, Save,
  the capture source, each slot's header, cells, play mode, trigger type,
  KL, PUNCH, sizes and its strip (as the slot's stem controls); the
  browser's favourites. A control that is not named stays black and white
  without an outline.

Not named, as no action does what they do: the sample deck's PLAY (the
actions play the track deck), its page buttons (the action steps through
the pages), Load… and New; the preview player (its play, seek and close
act on the preview loaded, the actions on the selected track); the
browser's track panel (it acts on its row and opens with a right-click,
which learn mode takes); the Track Editor (its deck is not one of the
decks the actions address). MIDI output (LEDs) is not learned from the
screen (the Controller Manager still does that).

## Scripting (built)

The language is **Rhai** (`rhai`, MIT or Apache-2.0, pure Rust; its
dependencies are MIT, Apache-2.0, CC0 or, for `smartstring`, MPL-2.0, all
compatible with GPL-3.0). A script gives one mapping behaviour a plain
mapping cannot express. What a script reads and does, its limits and three
examples: [scripting.md](scripting.md).

### Where scripts run

Controller input is handled off the audio thread: the MIDI and HID drivers
send their events through a channel to the interface thread, which maps
them to actions (`Controls::map`) and turns those into engine commands (the
lock-free command queue). Scripts run there, in place of the plain mapping:

- `MappingSet::map_source` checks a scripted mapping's input, port and
  layer as for any mapping, then hands it to the caller
  (`relative::Source::take_scripted`) instead of making a trigger; a native
  controller's scripted mappings are found with `MappingSet::scripted`
  (no modifier layer there: the driver keeps its own);
- `fades_control::script::Host` (no interface, unit-tested) compiles a
  script on its first event, runs it with `event`, `state`, `shown` and
  `elapsed` in scope, and returns an `Output`: the same (`Action`,
  `Trigger`) pairs a mapping gives, modifiers set, MIDI messages, timers
  and log lines;
- `Controls` (`crates/app/src/controls/scripts.rs`) executes those pairs
  like a mapping's, sets the port's modifiers, sends the MIDI to the output
  port named as the input, logs the lines and calls the script again when
  a timer falls due (with the controls' repeats; the frame is woken for
  it);
- the audio callback never runs a script, never waits for one and sees
  nothing new. Rhai is in `fades-control` only, which the engine does not
  depend on.

### Sandbox and limits

- Only what the host registers: no module loading (`no_module`), no
  `eval`, no clock of its own (`no_time`), `print` and `debug` go to the
  rate-limited log. No files, network, settings, library or other scripts.
- Names are checked when the script compiles (strict variables), so a
  mistyped name is an error as it is typed.
- Per run: 10,000 operations, 16 call levels, expression depth 48 (32 in
  functions), strings 1,024, arrays and maps 256, 64 variables, 32 actions;
  the state about 16 KB; 8 timers of up to 60 s; MIDI 200 messages and log
  10 lines a second (more are dropped). `unchecked` stays off.
- A script that fails to compile or run, or breaks a limit, is turned off
  until it is edited or the app restarts: a toast and the controls' message
  say so, and its mapping panel shows the error. Its timers go with it.

### Saved

The script is a `script` field of the mapping in the mappings file (left
out when empty; files without it read as no script). A build from before
scripts reads such a mapping as a plain one and drops the script when it
saves.
