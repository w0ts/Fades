# Agent instructions

Fades: DJ app in Rust (egui/eframe), macOS · Windows · Linux,
GPL-3.0-or-later. Workspace in `crates/*` (crate table in
`CONTRIBUTING.md`). Also: `web/` and `site.json` (the website).

Crates missing from the `CONTRIBUTING.md` table: `sampler` (sample decks),
`encode` (writes `.bstem` in Opus), `separate` (stem separation with an
ONNX model, downloaded with permission and verified by SHA-256) and `link`
(network tempo sync).

## Real-time audio

- No allocations, locks or I/O in the audio callback (`crates/engine`).
  Commands go through `rtrb`, freed data goes back through the garbage
  channel, state uses atomics/triple buffer.
- DSP/analysis refactors: check bit for bit against the previous output.
- Each channel's deck or sample deck and stem controls render on a worker
  thread of their own (`crates/engine/src/channel_workers.rs`): that
  rendering touches only its own channel; anything that needs several
  channels runs after, on the audio thread.

## Way of working

- Do only what is asked, with the smallest change.
- **No commits or pushes.** The user makes them.
- Worktrees: `scripts/new_worktree.py NAME` (a plain one takes four times the
  space). Build files nothing used lately: `scripts/clean_builds.py target`.
- `scripts/check.sh` (fmt, clippy pedantic `-D warnings`, tests) must pass
  when a change is done.
- Follow the practices in `CONTRIBUTING.md`: no duplication, rules in pure
  functions outside the UI with tests next to them, a single source of
  truth, tolerant persistence (read field by field, accept earlier
  versions), wiring tested with `App::offline()` in
  `crates/app/src/app/tests.rs`.
- Interface: visual rules in `docs/design.md`. Guarded by `ui_scan` (counts
  in `crates/app/src/ui_scan_baseline.txt` may only shrink):
  - New controls go through `toolkit`: no new `egui::Button`, `ui.button`,
    `small_button`, `ui.checkbox`, `ComboBox`, `Slider::new`, `DragValue`,
    `selectable_label` as a radio.
  - No literal sizes or colours in views: spacing, font sizes and fills come
    from the toolkit and `Theme`; text colour only via `toolkit::ink`.
  - One palette: a colour role is added once, in `Theme`; `toolkit::Palette`
    derives from it.
  - Dialogs use `toolkit::Popup`; no new `egui::Window`/`Area`, no new
    `cfg!(target_os = "ios")` size forks, no new `.weak()` notes.
- Write everything in the repo (docs, agent files, UI text, identifiers) in
  English.

## Public code rules

- New dependencies must be GPL-3.0 compatible. Fonts OFL only; icons and
  assets our own.
- Do not remove `#[serde(alias = …)]` or old table names in SQLite
  migrations: they read settings and mappings saved by earlier betas. When
  renaming something persisted, add an alias.
- Controller profiles live in `crates/control/profiles/<manufacturer>/`.
- `unsafe_code = "deny"` across the workspace. Every `#[allow]` states its
  reason and is removed once no longer needed.
- UI text is English only and goes through `i18n::tr`.
- The app sends no usage statistics.

## Names, trademarks and formats

- No names of other DJ applications, their manufacturers or their branded
  features in the UI, identifiers, docs or text. Use our own, generic
  names. Exceptions (nominative use): controller and mixer names for
  picking the device, the timecode record names (maker and product, for
  example "Traktor MK1 vinyl") for picking the record a deck is controlled
  with (the User, 2026-12-06), and the import/interop modules that already contain
  them (`crates/formats/src/interop.rs`, `crates/library/src/outside/`,
  `crates/app/src/browser/external.rs`, `crates/control/profiles/`), and
  the USB export (`crates/usb` and its page), which names the players and
  libraries a key is written for.
- **Write only our own formats**: other apps' files are read to import
  them, but everything Fades saves or exports uses its own formats
  (`.fades`, `.fstem`, `.fkit`, `.fctl`, `.fmap`, `set.json`…; files of the earlier name, `.backspn`, `.bstem`, `.bskit`, `.bsctl`, `.bsmap`, stay readable). Never write another
  application's format.
  **The one exception (the User, 2026-12-15): the USB export**
  (`crates/usb`), which writes the libraries DJ players read from a USB
  key. It writes to the key only, never to another app's files on the
  computer.
- Always describe the app's behaviour in our own words; never mention
  where a piece of logic comes from or how it was worked out.
- Do not copy code, tables, assets, skins, fonts, icons or samples from
  other applications.
- **MIT parts of the USB export (the User, 2026-12-15):** `crates/usb`
  contains parts derived from rekordbox-pdb, baken and onelibrary. Their
  credits stay in those files' headers and in `NOTICE`; the no-names and
  no-origin rules do not apply there.
- **The Elektron mark (the User, 2026-12-22):** the square mark only,
  without the word, as the cover of Overbridge decks
  (`crates/app/src/covers/mark.rs`); it is Elektron's trademark, used to
  name the box a deck plays; a note in `NOTICE`. Icons and assets stay our
  own everywhere else.
- **The other exception (the User, 2026-12-06): the timecode decoder from
  xwax** (GPL-3.0-only), for the timecode vinyl and CD support. It lives in
  its own crate (`crates/timecode`), with xwax's copyright and licence
  headers kept intact. Our own additions to it are GPL-3.0-only as well. The
  crate says so in its `Cargo.toml` (`license = "GPL-3.0-only"`), and because
  the app contains it, the app's own licence statement (README, `LICENSE`
  notes, site) must read GPL-3.0 for any build that includes it, not "or
  later": update those when the crate lands. The credit (name, copyright,
  link) goes only in that crate's headers and in `NOTICE`; the licence
  requires it, and so the no-names and no-origin rules above do not apply to
  those two places. The UI and all other docs stay generic ("timecode
  record"). Records xwax does not cover (Traktor MK2 is not in xwax itself)
  are recovered from the User's own recordings and written by us, not taken
  from other projects; anything else copied from another project needs the
  User's say first.

## User data

- The user's libraries and other apps' files are read only; work on
  copies, never on the originals.
- Never commit real data (`*.nml`, `*.tsi`, collections, personal paths or
  emails). `tests/fixtures/` only holds synthetic files.
- Tests against real data are opt-in (`#[ignore]`, enabled by
  `FADES_NML`, `FADES_TRANSIENTS`, `FADES_TSI`…), always on copies:
  `FADES_NML=/tmp/copy.nml scripts/check.sh`.
- To try the app without touching real data: `FADES_SETTINGS`,
  `FADES_LIBRARY` and `FADES_MAPPINGS` point to alternative files.

## Releases

`scripts/release.sh X.Y.Z[-suffix]` sets the workspace version, commits and
tags (only when the user asks). The `vX.Y.Z` tag must match `Cargo.toml`;
`.github/workflows/release.yml` publishes the installers.
