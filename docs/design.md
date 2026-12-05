# Interface design

Visual rules for the app (`crates/app`). Inspiration: the pricing page of an
open-source generative AI studio (ArtCraft), whose real CSS variables
(`:root` and `[data-theme=dark]`) were extracted in October 2026.

## Toolkit and colour language (new look, in progress)

The interface is moving to `crates/app/src/toolkit/` (one palette,
`Palette::STUDIO`; gallery with `FADES_GALLERY=1`). Done so far: the
mixer and the decks; every knob (`widgets::knob*`) and mode button
(`widgets::toggle*`) of the other screens draws with the toolkit too. The
Dark theme takes its blue and orange from the toolkit (`toolkit::BLUE`,
`toolkit::ORANGE`) for `accent`, `sync`, `play`, `master` and `cue`. Panel
surfaces come later. Colour carries meaning, and only
a little of it:

| Colour | Means | Examples |
| --- | --- | --- |
| Greys | A control at rest; white for values, pointers and caps | knobs, faders, unlit buttons |
| Blue (`lit`, `play`) | A mode or state that is on, and PLAY | sync, master, keylock, crossfader side, headphone cue |
| Green (`LOOP`) | Loops | loop size, loop switch, the loop on the waveforms |
| Orange (`sound`, `cue`) | Whatever changes the sound, and CUE | FX on and arcs, filter and every mixer FX, FX routing |
| Red (`danger`) | Warnings only | EQ kill, limiter working, clipping |
| Deck colours | Which deck something belongs to, never a control | deck letter |

No other colour on a control. Cue points take the colour of their type,
the same on pads, waveform marks, the browser preview, the cue list and
controller pads (`theme::cue_type`): Cue blue, Loop green, Load point cyan,
Fade in orange, Fade out purple, Drop a dusty brick red, Break a dusty
ochre (both duller and darker than Cue and Loop, so they never stand out
more), and grey for the grid marker. A cue's stored colour is kept with it
but not shown.

The rules below describe the screens not yet moved to the toolkit.

## The four rules

1. **A grid of lines, not of surfaces.** Cards (decks, mixer, FX units,
   browser) have the same colour as the window background
   (`base` = `surface`). What separates them is a shared 1 px line (`border`)
   (`layout::seam`, `theme::card`). No shadows and no gradients.
2. **Nothing rounded.** `border-radius: 0` on buttons, toggles, pads,
   chips, windows, menus, waveform wells and sliders. Knobs and their
   arcs stay circles (they are controls, not blocks).
3. **Three type registers.**
   - Running text: Inter Regular, 13.5 px (`Body`), 18 px (`Heading`).
   - Labels (*hud label*): Geist Mono Medium, 10–11 px, UPPERCASE,
     0.15 em tracking (`widgets::hud_label`, `widgets::caption`,
     section headers in Preferences, knob names).
   - Blocks (toggles, pads, transport, egui buttons): Geist Mono,
     11–13 px, UPPERCASE, 0.12 em tracking and 8 px side padding
     (`widgets::toggle`, `widgets::pad`, `widgets::transport`). A layout
     that reserves room for a block measures it
     (`toolkit::button::width`), never with a constant. egui's `Button` style is mono 11.5
     (no automatic uppercase: egui does not apply it).
   - Margins: the FX, deck and waveform cards run edge to edge of the
     window; only the browser content leaves 10 px on each side.
   - Numeric readouts (BPM, times, keys): `Monospace` 12.5 /
     `Small` 10.5, in Geist Mono.
4. **The pointer inverts.** A neutral control under the mouse swaps
   background and text (`invert` / `invert_fg`: white on black in dark,
   black on off-white in light); when pressed, the inverse drops to 80 %. A
   coloured control (deck, PLAY, SYNC on) does not invert: its colour
   drops to 90 % (80 % pressed) and the text stays the same. What is not a
   block (browser row, checkbox box, slider handle, Drum Machine step cell
   or FX grid cell) does not invert either: a 10 % ink tint
   (`control_hover`); off cells carry that tint at rest so they show on the
   background and rise halfway to `text_faint` under the mouse
   (`widgets::cell_fill`). The outline has the same width in every state
   and nothing expands: the control does not change size on hover (test
   `hovering_a_button_does_not_resize_it`). Every drop-down goes through
   `select::select` (or `search_combo` when it needs a search field): the
   shown text carries no colour of its own, so it inverts with the control
   (test `a_hovered_select_shows_its_text_in_the_inverted_colour`).
   Toolkit buttons (`toolkit::Button`) do not invert: an unlit one lifts
   one grey step under the mouse (`control` to `control_hover`, darker
   when pressed) and its text goes from `text_dim` to `text`; a lit one
   darkens by 10 % (25 % pressed).

## Tokens

CSS variables from that page → `theme::Theme` field, with the values
`theme::DARK` holds. The colours with alpha (`line`, `muted`, `faint`) are
stored already composited over the background (`theme::mix`), because in
the app every background is `base`.

| Variable | Dark | Field |
|---|---|---|
| `--bg` | `#1E1E20` | `base`, `surface` |
| `--bg-raised` | ink 8 % | `control` (buttons at rest) |
| `--bg-sunken` | `#060607` | `well` (waveforms, inputs) |
| `--ink` | `#F2F1EE` | `text` |
| `--muted` | ink 60 % | `text_dim` |
| `--faint` | ink 38 % | `text_faint` |
| `--line` | `#0A0A0B` (dark seams) | `border` |
| `--line-strong` | ink 40 % | `border_strong` (windows, popups, fader cap) |
| `--accent` | `#2F7BFF` (`toolkit::BLUE`) | `accent`, `sync`, `play`, `master` |
| `--accent-ink` | `#74AAFF` | `accent_ink` (accent as text, links) |
| `--invert-bg` / `--invert-fg` | `#FFFFFF` / `#0B0B0C` | `invert`, `invert_fg` |
| `--danger` | `#FF6259` | `danger` |
| orange | `#FF7A1A` (`toolkit::ORANGE`) | `cue` |
| decks A / B / C / D | `#1E88E5` `#B28F23` `#E0218A` `#43A047` | `decks` (fills; the theme and the controller screens). Never the UI's blue, orange, green or red |
| decks ink A / B / C / D | `#5AAEF0` `#E2C156` `#FF6FB5` `#7CCF7F` | `decks_ink` (deck as text on the background: deck letter) |

Own (not on the page): `control_hover` (touched knob or fader) ink 14 %;
`beat` ink 15 %; default `wave` `#3568C9`, `#2FD39C`, ink; `playhead`
white; selected rows `theme::SELECTED_ROW` `#223A5C`.

Chips (key, loudness) copy `plan-check`: the colour at 16 % over the
background behind text in that colour, no outline, and they keep upper and
lower case (musical keys need it).
The live key readout right of the master meter in the app's bar is such a
chip in the key's colour while it is sure; unsure, `text_dim` text and no
fill; with nothing tonal playing, a `text_faint` dash. It keeps the width of
its widest text, so the bar does not move as the key changes.

There is one theme, Dark.

## Popups

Every window is a `toolkit::popup::Popup` (the shared question,
`modal::Ask`, draws through it; add-ons get it from `addon::widgets`).
Popups do not block or dim the app: the decks stay reachable.

- **Frame**: `base` fill, 1 px `border_strong`, square corners, no
  shadow. The title is egui's window title; every popup has the close box
  (`theme::WindowExt::show_closable`).
- **Body**: the window margin (14 px). Lead text in `text`
  (`popup::lead`), hints in Inter 12 `text_dim` (`popup::hint`). Form
  rows: a 96 px caption column, then the field (`popup::field`). Checks
  use `widgets::check`, drop-downs `select::select`.
- **Error line**: in `danger`, right above the footer (`.error(…)`).
- **Footer**: a 1 px `border` seam and 10 px of room, then the actions
  that keep the popup open on the left (`.extra`), and at the right
  Cancel or Close (`.cancel`) then the one primary action at the far
  right. Footer buttons are toolkit buttons, 22 px high and at least
  72 wide. Roles (`toolkit::Role`): plain grey; **primary** a 1 px blue
  outline and `accent_ink` text (`.primary`); **danger** a 1 px red
  outline and red text for what deletes, overwrites or discards
  (`.danger`, `.extra_danger`, `Ask::danger`). The primary is named for
  what it does (Save, Analyse, Download), never "OK".
- **Keys**: Enter presses the primary, red or not: danger is a look only.
  A field that keeps Enter for itself (a multi-line field, a link field)
  turns it off with `.enter(false)`. Esc, the close box and Cancel give
  the same answer. Keys are read in one place, `modal::key`.
- **Sizes** (`popup::Size`): Small, a question, 360 wide; Medium, a form,
  480 wide (both fixed, in the middle of the window); Large, a list or a
  table, resizable, opening in the middle with a default and a minimum
  size.

## Tabs

A tab changes what is shown; a toggle (a lit block) changes how the app
behaves. Tabs are drawn by `toolkit::tabs::tabs`, mouse only (no keys):

- A 28 px strip across the page with a 1 px `border` seam under it.
  Labels in Geist Mono 11, capitals, 0.12 em tracking, 12 px each side.
- At rest `text_dim`; under the mouse a `control` tint and `text`;
  pressed `control_hover`; **selected** `text` with a 2 px `accent` bar
  on the seam; disabled `text_faint` with the reason as its tooltip.
  Tabs are not blocks: they never invert.
- After the label: a count in a chip (blue for work waiting, red for
  errors) and an `accent_ink` dot while that tab's work runs.
- Each page keeps its last tab while it is left.

## Pages

A page shown in the library's right pane (the Tagging page, an add-on's
pages) is drawn top to bottom with `toolkit::page`:

1. **Header**, 40 px (`page::header`): the title in Inter 18 and the status
   as a caption. The page's run switch (a toolkit button lit blue while the
   work runs) and the button to its settings sit in a toolbar under it,
   from the left, so a wide window does not leave them far from the title.
2. **Tabs**, when it has some, with a 2 px progress line under them while
   work runs (`page::progress_line`; under the toolbar on a page without
   tabs), in place of egui's progress bar. The footer line says what the run
   is on.
3. **Toolbar**, 34 px (`page::toolbar`): filters and search on the left,
   then the actions on what they show, right after them and not at the far
   right of a wide pane (the primary in its role, last). A page
   whose run acts on one target chosen in the toolbar (a drive) puts its run
   button right after that target, in the primary role (lit while it runs),
   instead of in the header.
4. **Content** (`page::content`, all the room down to the footer): one
   table, or a list and its detail split by
   `widgets::divider`. An empty table or list shows `page::empty` in its
   middle: the page's icon in `text_faint`, one line saying what is
   missing and at most one button that fixes it.
5. **Footer line**, 24 px (`page::footer`): a seam above, messages in
   Small 10.5 `text_dim`, errors in `danger`.

## Fonts

`crates/app/fonts/`: Inter Regular (text) and Geist Mono Medium (labels,
blocks, figures), both under the SIL Open Font License 1.1 (`OFL-*.txt` next to
each). They are registered ahead of egui's (`theme::fonts`), which stay as a
fallback for icons and emoji. The S4 screens (`screen.rs`) keep egui's
fonts: they are hardware, not this interface.

## Not adopted (for now)

- Archivo (large headlines) and Instrument Serif (decorative italic): the
  app has no headlines.
- Section numbering (`01/Pricing`), side digit ruler, corner ticks,
  3 % scanlines: web ornaments.
- Active block sliding between segments (Yearly/Monthly toggle):
  egui does not animate; the selected one is marked with the `accent` tint.
