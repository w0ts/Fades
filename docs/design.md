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
| Blue (`lit`) | A mode or state that is on | sync, master, keylock, crossfader side, headphone cue |
| Green (`LOOP`, `PLAY`) | Loops, and PLAY while it plays (a neon green, `#4AF26B`) | loop size, loop switch, the loop on the waveforms, the PLAY button |
| Orange (`sound`, `cue`) | Whatever changes the sound, and CUE | FX on and arcs, filter and every mixer FX, FX routing |
| Violet (`Theme::mix`) | The automatic transition on the waveforms | its span and bass swap on the playing deck, where the next track comes in |
| Soft green (`Theme::score_fill`) | How well a suggestion follows | the wash behind each row of the Next list, clear at the row's left edge, strongest where it marks the score (`browser/score_wash.rs`); a selected row keeps the plain selection fill |
| Red (`danger`) | Warnings only | EQ kill, limiter working, clipping |
| Deck colours | Which deck something belongs to, never a control | deck letter, the background of a deck's stem controls on the big view above the decks |

The stem controls on the big view above the decks sit on their deck's
colour at 12 % (`theme::deck_wash`, `theme::DECK_WASH`), from the strip's
left edge to where the lanes start, so the decks' blocks read apart; the
controls keep their own fills and do not move, and learn mode greys the
tint with the rest (tests in `app/tests/stem_wash.rs`).

With "Use the colour of the cover art instead" (General, off at first) the
same wash takes the colour of the loaded track's cover at 20 %
(`cover_colour`, `theme::COVER_WASH`): its most vivid hue, brought to one
brightness. A black and white cover leaves the card plain; a track without
a cover keeps its deck's colour.

An Overbridge deck takes the colour of its box's FUNC button as its deck
colour (`theme::func_colour`, `Theme::boxes`): Syntakt red-orange, Tonverk
green, Digitone II teal, Digitone amber; other boxes keep the deck's own
colour. Its cover is the Elektron mark (`covers/mark.rs`) on that colour's
wash.

No other colour on a control. Cue points take the colour of their type,
the same on pads, waveform marks, the browser preview, the cue list and
controller pads (`theme::cue_type`): Cue blue, Loop green, Load point cyan,
Fade in orange, Fade out purple, Drop a dusty brick red, Break a dusty
ochre (both duller and darker than Cue and Loop, so they never stand out
more), and grey for the grid marker. A cue's stored colour is kept with it
but not shown.

The rules below describe the screens not yet moved to the toolkit.

## Text: one style (`toolkit::ink`)

Every text colour comes from `toolkit::ink` (`fades_app::ink` for add-ons).
A text is drawn in an `Ink`, a meaning, never in a colour picked at the call
site: `ink::rich(text, Ink::Dim)`, `ink::label(ui, text, Ink::Accent)` or
`.color(Ink::Danger.color())`. Text on a block of a known fill goes through
`Ink::On(fill)` / `ink::on(fill)` (white or near black, whichever reads) or
`ink::readable_on(ink, fill)` (keeps the ink when it reaches 4.5:1, else
falls back), so dark ink on a dark fill cannot be written. A clickable text
keeps the same ink under the pointer (`ink::hover_ink()`).

| Ink | Use | Colour |
|---|---|---|
| `Text` | normal text, values | `text` (F2F1EE) |
| `Dim` | captions, units, descriptions, weak text, hints in fields | `text_dim` |
| `Faint` | the faintest hints (3:1 on every ground, incl. hovered and selected rows) | `text_faint` |
| `Accent` | headings, links, a lit value, the text of an active mode | `accent_ink` (74AAFF, 4.5:1; never the fill blue as text) |
| `Danger` | errors, warnings | `danger` |
| `Warn` | CUE, sound-changing things, warnings that are not errors | `cue` orange |
| `Good` / `Loop` | done, playing / loops | neon green / loop green |
| `OnWell`, `OnWellDim` | text on a dark well (waveform, scope, display) | `well_ink`, `well_dim` |
| `Deck(n)` | a deck's name or key as text | `deck_ink(n)` |
| `On(fill)` | text on a block of that fill | white or near black |

Disabled things fade by `disabled_alpha` (0.72), never lower: a disabled
text stays readable.

Two guards keep it so. A source scan (`toolkit/ink_scan.rs`) fails when a raw
colour literal (`Color32::WHITE`, `from_rgb`, `from_gray`...) is given to a
call that colours text; graphics (waveforms, the controller's pixel screens)
are listed with a reason. The contrast audit (`contrast_audit.rs`, test
`every_screen_reads`) paints the screens (main window, every Preferences
page, the hub, Next, popups) headlessly in the idle, hovered and pressed
states and fails when any text has a WCAG contrast under 3:1 against what is
painted under it; it cannot see text over images or custom-painted pixels.
A new screen goes into that test.

## The four rules

1. **A grid of lines, not of surfaces.** Cards (decks, mixer, FX units,
   browser) have the same colour as the window background
   (`base` = `surface`). What separates them is a shared 1 px line (`border`)
   (`layout::seam`, `theme::card`). No shadows and no gradients.
2. **Nothing rounded.** `border-radius: 0` on buttons, toggles, pads,
   chips, windows, menus, waveform wells and sliders. Knobs and their
   arcs stay circles (they are controls, not blocks).
   **One add / new button**: every action that makes something new (a
   playlist, a collection, a device, a kit, a condition) is
   `toolkit::add_button(ui, hint)`, a painted plus in a square icon button
   (22 px, 44 px on iOS, and a row's height in the library's left pane on a
   touch screen), the hint its tooltip and accessible label. Never
   a "+" or "New" text button; a text stays only in a popup footer (the
   dialog confirm) and in context-menu items.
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
4. **The pointer lifts.** A neutral stock control under the mouse (egui's own
   button, selectable label, drop-down) goes one grey step up and keeps its
   `text`: the hovered style's ink is also what egui paints on anything that
   draws no block (a clicked label, a checkbox, a frameless button), so it is
   never a dark ink (test
   `hovered_text_reads_on_every_surface_that_paints_no_block`). Toolkit
   blocks that ask for it (`Hover::Invert`) swap background and text
   (`invert` / `invert_fg`: white on black in dark,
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
   shown text carries no colour of its own, so it keeps `text` on the lifted
   control (test `a_hovered_select_keeps_its_text_colour`).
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
| `--accent` | `#2F7BFF` (`toolkit::BLUE`) | `accent`, `sync`, `master` |
| `--accent-ink` | `#74AAFF` | `accent_ink` (accent as text, links) |
| `--invert-bg` / `--invert-fg` | `#FFFFFF` / `#0B0B0C` | `invert`, `invert_fg` |
| `--danger` | `#FF6259` | `danger` |
| orange | `#FF7A1A` (`toolkit::ORANGE`) | `cue` |
| decks A / B / C / D | `#1E88E5` `#B28F23` `#43A047` `#E0218A` | `decks` (fills; the theme and the controller screens). Never the UI's blue, orange, green or red |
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

## The app's bar

The bar is one row as tall as its buttons (`bar_rows::ROW` =
`widgets::TOGGLE_HEIGHT`, 22 px) with `bar_rows::MARGIN` (3 px) above and
below: 28 px, the macOS title bar height. It is laid out from the start at
that height with every control centred on it, so all of them share one
centre line. Its buttons (icon buttons, toggles, the dynamics button), the
tempo box, the main knob (a 20 px dial and the 2 px a knob without a caption
keeps under it) and the master meter (two 8 px bars and a 4 px gain
reduction line, a point apart) are all 22 px tall. Tests
`every_control_of_the_bar_sits_on_one_centre_line` and
`the_buttons_of_the_bar_are_all_as_tall`.

Full screen is the system's own on every platform (`app::full_screen`). On
macOS the window's green button switches it and the bar has no button for it;
off macOS the bar has one, last on the right. The menu's Toggle Full Screen
(macOS) and Esc, when nothing else takes it, switch it too.

On a laptop screen with a camera housing, macOS keeps the window under the
strip beside the camera. The bar then goes up into that strip, in a small
window of its own (`app::strip`): the tools left of the camera, the master
section and the right side right of it (`app::notch`), and the decks take the
row it leaves. The menu bar stays away meanwhile. When the bar's groups do not
fit beside the camera, the bar stays in the window.

When its controls do not fit across the window, the bar takes **two rows**
instead of squeezing or dropping any (`app::bar_rows`): the first holds the
tools, transport, tempo and sync (snap, quantize, the sync and clock
buttons, the metronome, the tempo box, AUTO, MASTER), after the window
buttons' room on macOS; the second the master section (the main knob, the
dynamics button, the meter, the live key readout when it fits) and the right
side (REC, LEARN, "?", the layout, full screen). Each row has its own centre
line; the rows are `ROW_GAP` (4 px) apart, and the bar is
`bar_rows::height(rows)` tall, so the decks and everything under it start
below it. The choice is made from the groups' widths measured at the last
frame: one row whenever the two groups and the right side fit side by side.
In one row the master section is centred in the bar, but moves left rather
than run under the right side. Tests in `app/tests/title_bar.rs`
(`a_narrow_bar_wraps_onto_two_rows_with_every_control_whole`,
`a_wide_bar_is_one_row_with_nothing_covered`).

The tempo box sits tight around its number (3 px each side). A click on it
taps the clock's tempo, as a controller's tap button does (an accent outline
while the taps are being counted); with the internal clock as the tempo
master, a drag changes the tempo and a double-click opens it for typing
(Enter or a click elsewhere sets it, Esc leaves it). The second click of a
double-click opens typing instead of tapping again, so a double-click never
sets a tempo. The metronome tick is an icon button (a metronome with its
weighted arm). The MIDI clock's offsets are not in the bar: each MIDI clock
output has its own, by its name, on the Sync preferences page.

The MIDI clock has no play button: with MIDI Clock Out on (Link & MIDI Sync page) it
starts when a deck starts playing, as the app counts it (a DVS deck whose
record stands still, or the Track Editor's deck, does not count), and stops
once no deck has played for "Stop the clock after" (seconds, default 10;
`midi_clock_gate.rs`).

The status bar under the library keeps only what changes while playing: the
audio health dot, the load and the dropout counters. The device, sample
rate, buffer, latency and outputs are in Preferences; the list's statistics
are not shown.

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
- **Esc closes one layer, the topmost** (one rule, `escape::target`;
  each window asks `escape::begin` once a frame). In order: (1) a focused
  text field keeps Esc and cancels its typing (the tempo box, a search
  box, an inline rename, a cue's name); a popup's own field (the name a
  rename asks for) belongs to the popup, so Esc there cancels the popup;
  (2) learn mode (its lists, its panel, then leaving it); (3) an open
  menu, list or drop-down (right-click menus, drop-downs, the deck's DVS,
  cue and layout panels, the mixer's input list, the browser's column,
  rating and AUTO menus); (4) the topmost popup window or dialog; (5) the
  Preferences window. A popup under a menu, or behind another popup,
  stays for the next Esc.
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

The Tagging page's Fill Tags looks each track up by the library row's artist,
title and album (the length only judges the answers); an empty artist or title
is taken from an "Artist - Title" file name for the search alone. It stores six
text fields (genre, comments, label, catalogue number, release date), never the
artist or title, and no cover: the services' terms do not allow keeping their
images.

Writing tags into the files tells a batch's failures once, when the batch is
over: one file's own message, or "N files could not be tagged … The first:
<path>" (`tag_writer::summary`), never one pop-up per file.

## The library's left pane

The tree's pane is 210 px wide at first; its right edge drags it between
150 and 500 px. The width is kept in the settings once the drag ends
(`browser_left_width`; a file without it, or with a bad value, gives 210).

Two small tabs (`toolkit::button::TAB`) stand on that border, at its top
(`browser/border_tabs.rs`): the first folds the pane away and brings it
back (`browser_sources_hidden`), the second shows or hides the Next area's
cards and the favorites together (`match_cards`, `show_favorites`). Folded,
they stay against the left edge at the same height. A touch screen has no
tabs: its buttons are the phone's column and the iPad's favorites bar.

On a touch screen the pane has one rhythm (`widgets::touch_rows`): every
top-level row, plain, folding or a caption, with or without a +, is
`phone::Metrics::row` tall (42.5 on a phone, 38 on an iPad) and the rows
follow each other without a gap; the + fits in its row and the selected
row's bar ends where it starts. The rows inside a section are three quarters
of that (`widgets::inner_row`) at every depth. Every fold arrow is the same
triangle. Tests in `app/tests/hub/pane_rows.rs`.

## Collections in the library tree

A collection is a name and a set of music folders; one or more are on at
a time and the lists show the tracks of all of them (rules in
`collections.rs`, the menu in `browser/collections_menu.rs`).

- **The Collection entry** reads the names of the collections on, joined
  by " + " ("Collection" while there is only the one every library starts
  with).
- **Its right-click menu** starts with the collections: a weak caption,
  then one entry each with a tick when on. A click switches it and the
  menu stays open, so several can be ticked in a row; the last one on is
  greyed, its tooltip says why. Then New collection…, then Edit with a
  submenu per collection (Rename…, Add folder…, Remove folder ▸, Clear
  collection…, Delete collection…, the last never offered for the only
  collection), then the list's own entries as for any list.
- **Collections other devices sent** (Fades Sync) come under their own
  caption, "From other devices", after the local ones: a tick each, on by
  default, read only (no Edit entry, never written back). A track one of
  them holds is not also loose in the first collection, so the first can
  be deleted whenever any other collection, local or sent, stays; the
  last one on stays on.
- **Names** are asked in a Small popup with the reason a name is refused
  on its error line (empty, or taken ignoring case).
- **Clear and Delete** ask first with the danger role and name the
  collection; Delete says that no file and no track is deleted.
- **FOLDERS' +** asks which collection the folders picked join: a Small
  popup, "Add Folder", one radio per collection, the first collection on
  chosen at first (no popup while there is only one collection). A folder
  added to a collection that is on is scanned and shown.
- **A music folder's right-click menu** in FOLDERS: Import Folder as
  Playlist, Scan ▸ (Scan for New Files, Full Rescan, Quick Scan, Scan All
  Folders for New Files), Show in Finder (Explorer, Files), Move to
  Collection ▸ (the collections not holding it; its tracks follow it, as a
  track belongs to the collection of its folder), then Remove from List…,
  which asks first: keep its tracks, or remove them too (danger role,
  never a file). Scanning and showing are greyed while the folder's drive
  is away or the folder is not found, the tooltip says which.
- **A music folder's tooltip** gives its path, whether it is connected
  (or its drive away, or not found), its track count and its last scan
  ("Scanned 5 min ago"); a folder that cannot be reached shows dimmed.

## Notes and comments on playlists

A regular playlist (not a folder, a smartlist or a history) can have a
note, and each of its entries a comment (rules in
`library/src/playlist_notes.rs`, the windows in
`browser/playlist_notes.rs`).

- **The note** is free text, up to 20,000 characters, opened from the
  playlist's right-click menu, **Notes…**. The window has no OK button: it
  saves a moment after typing stops and when it is closed, and says
  "Saving…" or "Saved" above the text. A playlist with a note shows a ¶
  after its name in the tree; the tooltip gives the note's first lines.
- **A comment** is one line of up to 500 characters about a track in that
  playlist only. It belongs to the entry, not to the track: the same track
  in two playlists has two comments, and a track that is twice in one
  playlist has one for each place. It stays with its entry when the list
  is reordered, consolidated or moved, and goes when the entry is removed.
- **Where to write it**: the **Playlist comment** column (hidden at first;
  it is offered only while a regular playlist is shown, click a cell of the
  selected row to edit it, Enter keeps it, Esc cancels) or **Comment…** in
  the track's right-click panel, group "This playlist", for one selected
  track.
- **Search** in the track list also finds the words of a comment while that
  playlist is shown.
- **Duplicate playlist** copies the note and the comments. **Remove
  Duplicates from Playlist** keeps the first entry of a track and its
  comment; if that one has none it takes the comment of one it removes.
- **Export playlist** to a Fades file keeps the note and the comments (an
  M3U file has no place for them); **Print list** puts the note under the
  title and adds the comment column when the playlist has comments.
- A library rebuilt from another application's collection file starts
  without notes and comments, as that file has no place for them.

## Guest drives in the library tree

GUESTS lists only external drives and removable media: USB keys, external
SSDs and disks, SD cards (rules in `drive_watch/kind.rs`, candidates in
`guests/mod.rs`). A partition or volume of the computer's own disk, a
mounted disk image and a network share never show there, nor the drive
the system, the home folder or the app's data are on, nor the drives the
collection's music folders are on. A drive whose kind the system cannot
tell (Windows for now) counts as external. A drive switched "Not a guest
drive" stays off, by its name; there is no switch to turn an internal
partition into a guest.

## Deleted files

Every file the person deletes (a track's file, a recording, a recorded set,
a merged copy, a drum kit, a sound of one) goes to the trash, through
`trash::Trash::put`, on a thread. What the app holds about it leaves only
once the file is there. What the trash refuses stays as it was, and deleting
it for good is a question of its own.

- **Computers** use the system's Trash: it keeps and empties it, so there
  is no page and no setting. It gives back only the file, so Fades remembers
  the track (`trash/memory.rs`, the `.deleted` folder of the app's data, the
  oldest going beyond 100 MB). The same audio, found by a scan or added by
  hand under any name, is that track again, unless the collection has that
  audio already. A file loaded on a deck before it was recognised stays new.
  Files that come by sharing are not looked up.
- **iPhone and iPad** use Fades' own (`trash/own.rs`, the `.trash` folder of
  the app's data). It keeps what the library held too, so Put Back brings a
  track back with its cues, grid, tags, places and plays, never over another
  file. **Trash** is the last row of the left pane, shown while it holds
  something. At the start and once a day, what stayed as long as was chosen
  is deleted for good, and said in one line. Only what an item's own record
  names is ever deleted; an item whose record cannot be read stays.
- **How long** is kept in the trash itself (`trash/keep.rs`), not in the
  settings: a reset or an unreadable settings file never changes it. A choice
  that cannot be read shows and acts as Until emptied. After a jump of the
  clock of more than 60 days nothing is deleted for a day.
- **A drum kit** goes as its whole folder and comes back beside a kit that
  took its place. A sound comes back as the last of its kit, with its level
  and patterns; if the kit is gone, in a new kit of that name.
- **Empty Trash** is on the page and under Preferences › Library › File
  management: one question, with the count and the size.

## Preferences pages

The list on the left, in this order (`prefs::Page::ALL`): Features,
Audio, Decks, Layouts, Sampler, Drum Machine, Effects, Library, Next,
Performance, Sync, Controllers, Recording, then the add-on's page. There is
no General page.

- **Performance** holds the device test: the last result in a line, Test
  this device (off with the reason as its tooltip while a deck plays), a
  progress bar with Cancel, and the limits (Maximum Decks, Live Stems, on iOS
  Stem Model Quality), each Automatic or a manual value marked "(manual)",
  and the switch for separating a stopped deck's track.

- **Audio** has the mixer too (there is no Mixer page): a tab strip at its
  top, Internal | External (`Settings.external_mixer.on`), then Audio Setup,
  Output Routing, Input Routing and Mixer. With External, the outputs of the
  external mixer and the two controls the app keeps (Master Volume, Gain)
  take the place of the headphone monitor, and the Mixer section leaves out
  the filter, EQ and limiter rows (their settings stay stored). The mixer in
  the window leaves them out too, with the master meter and the dynamics
  button: the strips close up (`mixer_layout::Facts::external`), no gaps.
- **Audio** also holds the global actions (Report a Problem, Show Log File,
  Reset All Settings) everywhere but macOS, where they are in the Help menu.
- **Library** holds only the library's own settings: browser details,
  file management, analysis, tagging. Among them, how far back a play dims
  a track in the list: "This session" (since Fades started) or "Last 24
  hours" (from the play history, so it holds over a restart and midnight).
  Column widths dragged, or fitted by a double click on a column's right
  separator, are kept per column for every list and the next start
  (`ColumnLayout`).
- **No music folders in Preferences**: they are managed in the browser's
  left pane, in the FOLDERS section (adding, scanning, moving between
  collections, removing).
- **Next** holds the matches' filters and ranking, AUTO's transition and
  the similarity model. With no deck followed, the Next list shows 200
  random tracks drawn from those it may show (the collections on, the
  played ones left out; `Matching::set_scope`), a new draw each time it
  opens; following a deck, it ranks again only when the deck's tempo moves
  more than 2 BPM (`matching/tempo_anchor.rs`). The Next list keeps the
  suggestion order: no row number, no score column (the row's wash shows
  it), and its headers do not sort.
- **Sampler** holds the sample decks, apart from the mixer.
- **Drum Machine** has its own page: the kits and the patterns.
- **Effects** holds the units' routing and Restore parameters when
  switching FX. 2 or 4 FX units is set in the FX row's and the mixer's
  right-click panels. The Mixer FX section (Fade out when
  switched off, Fade time) is on the page too. The FX pre-selection list
  is not in Preferences. The four mixer FX slots are chosen in the
  mixer's right-click panel, under the columns.
- **DVS** is listed while the DVS feature is on: Every Deck (Knock
  Tolerance, Needle Lift, Needle Drop Distance, Smoothing, Defaults, then
  Needle Lifted and Absolute Mode), Calibration (each input pair's Balance,
  Phase and Reset; measured by itself once per session, on the first steady
  play, unless set by hand; Auto in the deck's DVS panel measures again) and
  Decks (each DVS deck's record, speed, input, input level and polarity).
  The deck's DVS panel edits the same settings.
- **Sync** holds External Sync only (the clock and its outputs); it leaves
  the list with the External Sync feature off.
- **Fades Sync** is the person's own devices, and is always in the list.
  They find each other by device ID, on the same network or over the
  internet (through the Syncthing-compatible engine, `crates/bep`). The
  page follows Syncthing's main page, one job per area, top to bottom, and
  works at iPhone width and in full-screen Preferences:
  - **The banner** (a card): where things stand in one strong line, and
    one button. The line is, in this order: "Not syncing: <why>" (it could
    not start), "Not syncing yet. Add a device below." (no device),
    "Sync is off.", "Paused.
    Resume a device below.", "Waiting for your answer to a question.",
    "Syncing… 12 of 340 files" (audio coming), "Syncing…" (a round runs,
    with what it is doing in a small weak line under it), "Waiting for
    your devices to connect." and "Up to date · 1 device connected".
    Nothing syncs before the **Syncing** checkbox is ticked the first time.
    Under it, what is about this device only: the mobile options (iPhone
    and iPad) and **Remove tracks without audio**.
  - **This device**: its name (editable, the system's name as the hint);
    the device ID in monospace with Copy ID and Show QR code (the QR holds
    the ID alone); the switch **Let other devices find this one**, on by
    default, with a short weak text of what it contacts (the discovery
    servers, a relay, the router, this network; each can be switched off
    under Diagnostics).
  - **Devices**, with **+ Add device** beside the heading. A device asking
    to connect is a card at the top: "<name> (<short ID>) wants to
    connect" with Accept and Reject (danger: remembered, under
    Diagnostics); never accepted without the answer. While the page is
    not open the same question shows anywhere in the app (Accept, Reject,
    Ignore for now). Then one card per device: a state dot (lit:
    connected), its name (the one it announces, until renamed; the short
    ID while it has none), how it is connected (Local network, Direct,
    Relay, Not connected, Paused), a status line ("Up to date, 2 min
    ago", "Receiving audio 12 of 340", "Not seen yet"…), Pause / Resume and Remove, and a
    body. A click anywhere in a closed card opens it; a click anywhere on an
    open card's top line closes it. In the body, a
    folded **Details**: Rename (an inline field; Enter or leaving it keeps
    the name, Escape cancels, empty brings the device's own name back), the
    full ID, the last error, and a folded **Advanced** with the optional
    Address (empty: found through discovery and relays). While a sync goes on the card has a line, a bar
    and a small line per direction ("Receiving 1.2 GB of 3.4 GB · 35 %",
    "Tracks · 8.1 MB/s · 4 min left"): they keep their height, a pause reads
    0 B/s, and they go once, 20 s after the last of it. Before the totals are
    known it says "Comparing lists…".
  - **Shared with <name>**, in the open card of an own device, is the
    pair's one list, the same on both devices' cards: Controller mappings,
    Kits (only with the drum machine) and Preferences as three ticks, then
    the collections and playlists of both libraries with their tracks here
    and there, and where one is that only one device has. A tick on either
    device is a tick on both, and goes both ways; nothing is ticked to
    begin with. Choose… shows all there are, folders indented; a ticked
    folder takes its playlists along. A smart list works out its own tracks on
    each device; a file path rule also goes by where the other device has the
    file (`syncdata/src/place_db.rs`), as each files its music its own way.
    A shared collection's counts leave out a track the other device has only
    in a collection that is not shared. When that track is a second copy of
    one that is shared (they were merged there), and both files are here, the
    second one goes to the trash, unless something here uses it
    (`sync_host/leaving/copies.rs`). Unticking deletes nothing. Two
    different lists of the same name are asked about on both devices
    (Merge / Rename the one here / Later), in a Popup and on the card; the
    first answer counts. Most of a shared collection gone at once on one
    device is asked about there, the same way (Remove there too / Keep them
    / Later), and nothing is removed before the answer. The status line is the pair's
    (`sync_host/pair_line.rs`): both cards say the same. Someone else's
    device keeps its own list ("Share with"), and is asked first. No other
    section and no tick per device elsewhere.
  - **Add a device** is one dialog (the Popup pattern, above Preferences
    when they fill the screen): the device ID field (focused), Scan QR
    code (iOS only) and Paste ID, then Cancel (Esc) / Add device (Enter,
    enabled once something is typed). No name, no address, no question:
    what it gets is ticked on its card. A wrong or own ID
    says why in red and the dialog stays.
  - **The rule of sharing** (`sync_host/given.rs` for what a device is
    given, `syncdata/src/pair.rs` for the list the two share,
    `syncdata/src/given.rs` for what is taken): each device publishes what
    the pair shares; the other takes exactly that, audio included, when it fits the free space (with
    the audio already coming from the other devices) and the
    cellular option allows it. Unticking sends nothing new and deletes
    nothing there. A kind of settings is withheld by the device that
    receives, which passes over the files of a device that does not give it
    that kind: all devices share one settings folder, and a file left out
    of it would read as a deletion.
    *Settings of an earlier version:* nothing is carried over: every pair
    starts with nothing ticked, and what is on a device stays there.
    *A device not updated yet:* what it sends is taken as was chosen here
    before; it takes what was chosen on it, with no more audio than it is
    given, and an unticked kind reaches it unless it is off for every
    device.
  - **Diagnostics**, folded, at the bottom, the only place for details:
    ONE log of time-stamped lines (the last 500; what connected, rounds,
    audio, errors, what the person did here; no secret) with Copy log;
    the facts (the port, the last sync, what this device announced, why
    each device that is not connected is not); the network switches
    (Global discovery, Relays, Port forwarding, Find devices on this
    network, Broadcast discovery, which is not on iPhone and iPad); and
    the **Rejected devices**, each with Unreject.

  With no device listed and the switch off nothing runs and nothing
  listens. A sync that would remove many rows asks first, anywhere in the
  app, with what would go. A track whose audio is not on this device shows
  greyed ("No audio on this device") and does not load. What a sync
  replaces in mappings, kits or preferences is kept first (Library page,
  Backup).
- **Fades Share** is other people nearby, and is always in the list. It
  holds **Receive from other people**: one switch, off until turned on,
  with "Turn off after: 1 hour / 12 hours" (default 1 hour, no "never"),
  the time left ("Receiving, off in 47 min"), the sentence "Receiving
  turned off after 1 hour" once it ran out, the blocked devices with
  Unblock, and the people whose playlists were received, with Forget.
  Nothing listens or is announced while it is off. Sending lives where the
  thing is: "Send to…" in the right-click menu of a regular playlist in the
  library tree, and next to Duplicate in the Mapping row of the controller
  page. It opens a popup that lists the nearby devices with Receive on,
  says what is sent (names, counts, size, audio included) and that the
  other person keeps a copy, and shows the status in plain words. On the
  other device a popup shows anywhere in the app: "<name> wants to send you
  "<thing>" (24 tracks, 180 MB, with audio)" with Accept, Decline and Block
  this device. It never blocks audio, and Enter and Esc do not answer it.
  What was received is listed in the library under RECEIVED, read only.
- **The add-on's page** is named after the add-on and listed only while
  one is plugged in. Its rows come from `Addon::settings_ui`; its update
  rows (how its edition gets new versions) are drawn on that page through
  `Addon::updates_ui`.
- **Add-ons in files of their own** (macOS and Windows, `addon::files`) have a
  section at the end of the General page while there are any: a switch for
  each, with its name and version. One made for another version of the app
  has a note in place of the switch. An add-on is an app of its own in
  Applications (on Windows one with its own installer) that only holds it: the
  app finds it there at its start and asks once, and once its app is deleted
  the next start is without it. Switching
  one on asks the same question; the question waits while the setup fills the
  window. macOS blocks a downloaded add-on: the question says so, and after
  "Add" the app unblocks it itself, with no Terminal step. After the app was
  changed by hand, an add-on in use that says where its files come from is
  fetched for the new version without a question; a toast says it fits again.
- A page with no section to show (every one switched off, or not on this
  system) leaves the list. Search finds every setting and opens its page.
  Which page is open is not saved: Preferences open on the Audio page.

## The deck's pad row

Under the transport row, from the left: the eight pads, the pad mode
picker, the slice size list (Freeze only), then the three panel tabs. All
are 24 px tall (`PAD_HEIGHT`). The pads take what the rest leaves; the
last tab ends at the body's right edge, exactly where the transport row's
loop switch ends (the transport row puts what its loop sizes leave before
IN, so IN, OUT and the switch stand against that edge). A narrow deck
shrinks both rows' buttons and gaps together; the edge stays shared.

- **Pad mode picker** (an icon button, 30 × 24 px, tooltip "Pad mode:
  <name>"): shows the current mode's icon; a click opens the list of the
  six modes, each with its icon and name, the current one marked. Icons:
  Hot cues + stems (a cue marker, three short bars beside it), Hot cues
  (two cue markers), Beat jump (a curved arrow hopping over a baseline),
  Loops (a circling arrow), Freeze (a snowflake), Move (two arrows, one
  each way, one over the other). The modes: Hot cues + stems, Hot cues,
  Beat jump, Loops, Freeze, Move. It is the
  deck's one pad mode (`deck_pad_mode`): the S4 MK2's pads follow it, and a
  mode picked in the MK2's selector (SHIFT tap and hold; pads 1–4, then
  remix slot button 1 for Freeze and 2 for Move) shows here. A deck starts
  on Hot cues; a controller with pad modes gives its own mode when it comes.
- **Pads** of the mode: the hot cues (in Hot cues + stems the deck's stems
  on pads 5–8 when it has stems; a set hot cue pad dragged onto another
  moves its cue there, swapping with the cue that pad had: a copy of the
  pad follows the pointer and the pad it would land on gets a 2 px `text`
  outline; a click still plays it); beat jumps back on 1–4 and forward on 5–8;
  loop sizes; in **Freeze** the eight slices (lit while held, half lit the
  slice playing) with the slice size list (a 36 × 24 px text button
  opening its list) right of the pad mode picker, shown only there; in **Move** steps of 1/4, 1/8, 1/16 and 1/32 beat
  back on 1–4 and 1/32 to 1/4 forward on 5–8 (`‹ 1/4` … `1/4 ›`, in `cue`),
  moving the loop playing instead of the playhead. Entering Freeze freezes
  the deck; leaving it, or the deck leaving its frozen region, ends the
  freeze and the list goes back to the mode before.
- **Panel tabs**: icon buttons as wide as the old text tabs (32 × 24 px),
  their names as tooltips: move (an arrow each way), cue (a marker on a
  line), grid (beat lines, the downbeat taller). Each is learnable
  (`DeckPanel`).

## The height of the waveforms above the decks

Each row of decks (A/B, C/D) has its own height for its waveforms above the
decks: the bottom edge of the row's lowest one is dragged
(`app::strip_size`). With four decks the line between B and C resizes A and
B's, the line over the lower decks C and D's. The edge lights up in the
accent colour under the pointer, like the edge of the library's left pane; a
double-click goes back to the row's usual height. The decks and the other
row's waveforms keep their size: the library gives the room, down to its
least height. A strip dragged too short for its stem controls hands them to
the decks (`strip::room`), and takes them back when it is taller. In a window too short for the heights
kept, the strips take what there is, C and D's giving way first.

## Fingers on a waveform

On a touch screen, on every big waveform, in the deck and above the decks:

- **One finger slid right or left** speeds the playing deck up or slows it
  down while it moves, at most 10 %, as a jog wheel's ring does. On a synced
  deck the new phase is kept. A stopped deck has no speed to bend: the finger
  moves the track. A tap still searches.
- **Two fingers slid** (`two_fingers`) hold the track and move it with them,
  as a mouse's drag does; one finger up, the deck goes on as it was.
- **Two fingers spread or pinched** zoom it in or out, on every deck, as
  − / + do. They may be on two different waveforms, where a slide does
  nothing.

Which of the two a pair does settles after 10 points and holds until a finger
lifts: a zoom never moves the track, and a slide never zooms. The second
finger takes the waveform from the first. A mouse or a trackpad drags the
track as ever.

## Deck types

A deck's right-click panel picks its type in the Deck column: Track,
Sample, Live Input and DVS (a turntable icon). A DVS deck is a track deck
the record on a turntable moves; picking it turns the Timecode feature on,
so the entry never depends on that switch. Its transport row has a DVS
button where PLAY is on other decks (the turntable icon: lit blue while the
record's code reads, half lit on a signal whose code does not, grey without
a signal or an input chosen). What to do then is in the button's tooltip and at the top of its
panel; the deck itself shows no message. The DVS button opens the deck's DVS panel,
the one place its DVS settings are
made and kept per deck: record, speed, input pair (the live input deck's
list, stereo pairs only, with a meter per input; no mixer strip has an
input selector),
then the signal band, then phono, polarity, what a lifted needle does
(Needle Lifted: Play on or Stop) and how a deck in ABS follows its needle
(Absolute Mode). Exact: the record's time is the track's time and only the
record moves the deck, so its hot cues, loops, REV, beat jumps and SYNC are
greyed, with the reason on hover, and do nothing from any source; MASTER
stays. Adaptive (the default): the record side spans the track, cues, loops and SYNC work,
and a needle drop counts from where the deck is: the groove the needle left
is the playhead, the first and last 10 s of the side are the track's start
and end. Needle Lifted and Absolute
Mode are each one setting for every deck, shown in each panel: a change in
one deck's panel changes it for all. The whole panel
is one two-column layout: the labels in a column as wide as the widest,
the values in a second column starting at the same x on every row,
the signal band's included. The signal band, right under the input pair,
is the scope's height (110 px): in the label column only the Signal label,
on the baseline of the band's first line; in the value column, on the left,
the signal text stacked, each line on one line (the lock lamp and state,
END near the label; the speed, "inverted"; the share read as a bar in
`accent`; the level; the steadiness), its first line at the band's top,
and on the right, against the panel's edge, the X/Y scope of the input,
always shown, and beside it, as tall, the chosen pair's input meter: the
mixer's peak bars (left, right) with a `text` mark holding the highest peak
for a second, under a clip light in `danger`, lit for a second after the
input reached full scale (the live input deck's meter and light). The
steadiness is how steady the record's speed is over the last two seconds:
the spread of the speed read, a steady pitch fader move left out, as a
short bar (full when steady, empty at a 1 % spread) in `play` when steady,
`cue` when wobbly, `danger` when bad, and the spread as "±0.07 %"; an
empty bar and "±– %" while the record is not read. The panel is 360 px
wide; its hint and settings texts wrap. The panel stays open while it is used (its switches,
and its drop-downs' lists); it closes on a click outside it, on Esc (an
open list first), or on a second click of the button. Beside the DVS
button, where CUE is on other decks: the ABS/REL/INT mode button, the only
place the mode is set (saved per deck); the deck never changes it on its
own. Both are as small as the row's other buttons, the usual 4 px apart
(PLAY and CUE on other decks stand 2 px apart; groups of buttons are 8 px
apart). Near the label the signal line's END says, on hover,
that the deck plays on without taking its place from the needle. PLAY, CUE
and CUP do nothing on a DVS deck from any source (a controller, the
keyboard, a fader start): the record plays it. The sync row carries neither
button; until the
deck reads a signal it says why there, in `cue` (no input, a silent pair,
a saved pair the device lacks).
Preferences has only the DVS feature switch (first on the Features page and
atop the Audio page). Switched off, DVS is not offered in the Deck type group
and a mapping cannot make a DVS deck; the DVS decks become track decks (no
CUP hiding, no DVS button), and switching it on brings them back as DVS
with their saved settings. In the group DVS sits under Track.
A DVS deck has no CUP (the record plays the deck). Its tempo and pitch
readouts follow the record through a
short lag so the number can be read. In learn mode each type's entry carries its
mapping (the deck type switch, Live Input, DVS). The deck count sits under
the readouts, so no column is taller than the overview's.

The big waveform is one choice in that panel (`BigWave`): off, in the deck,
above the decks (a strip per deck, its height dragged with the mouse), above
the decks whole (the same strips, never split by stem) or interleaved (the two
decks of a row in one strip, half a wave each). In the deck and above, a
track's stems split it into a lane each, with the stems' controls in front of
the lanes; whole and interleaved show whole waveforms. Whenever the controls
have no place on the big waveform (off, whole, interleaved, or a strip too
short for them) they take a row in the deck, Micro included.

A Live Input deck plays an audio input, so it shows none of a track deck's
controls: no sync row (SYNC, MASTER, phase meter, bends), no tempo fader,
no transport (PLAY, CUE, CUP, REV, loop sizes, IN/OUT), no hotcue
pads, no MOVE/CUE/GRID tabs or panels, no pad modes. Under its header, at
the deck's height in every size, its panel takes all the rest, left to
right: the input picker (the inputs it plays with their meter inside the
button; its list has the stereo pairs, a line, then each input alone, a
meter per entry; the same list and setting as the audio settings) over
the GAIN knob (−24 to +24 dB, a 1 dB step, double-click 0 dB; its dB
under it when the panel is tall enough); two meters side by side, RAW
(the device's input meters before the gain, a `text` mark holding the
highest peak for a second) and GAIN (the deck's signal after the gain,
with an RMS line), each under a clip light in `danger`, their names under
them; the stereo spread, a square as tall as the panel (up to 220 px):
each frame after the gain as a dot, the mid upwards and the side across,
so mono is a vertical line and wide stereo a cloud, scaled to the loudest
dot; then the spectrum and the scope, NO SIGNAL over them while nothing
comes in. Three switches in their top right corner, STEREO, SPEC and
SCOPE (the parts' order), lit in `lit` blue while on, show and hide them:
STEREO on its own (off, the spectrum and scope take the square's width),
SPEC and SCOPE so that one of the two always stays on; the choice is kept
per deck (a file without it shows the spread). The signal drawn there
takes the meters' colours (`meter`): blue, orange from −6 dBFS, red at
full scale (the clip light's threshold): the spread's dots by their
louder channel, the scope by each column's peak, the spectrum's bars by
their band's level (0 dB is a full-scale sine). In a short
panel the picker and the knob stand side by side and the names go. A live
C or D shown as its mixer strip draws the same panel in the place it
leaves. Its mixer strip has no key and no input selector; its cue and
crossfader side come right under the FX routing, and the strip keeps a
track strip's height.

## Learn mode

While MIDI learn runs from the screen (`learn_mode`, see
`docs/midi-learn/design.md`), the whole interface turns black and white and
yellow (`learn_mode::YELLOW`) marks the controls a controller drives: a 1.5
px yellow outline with a 22 % yellow tint. A free control gets a 1 px grey
outline; the control waiting for the controller a 3 px white one. The
outline thickens under the pointer and never changes the control's size.
Yellow is used nowhere else. Learn mode's bar sits at the bottom, a
`base` strip with a 1 px `border_strong` frame, square corners.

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
