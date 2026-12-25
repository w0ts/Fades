# Contributing to Fades

## Workspace

| Crate | What it does |
|---|---|
| `crates/formats` | Readers for `collection.nml`, the transient cache, `.tsi` mappings and `.stem.mp4`; own stem format (`.bstem`, Opus) |
| `crates/decode` | MP3, AAC/M4A, ALAC, FLAC, WAV, AIFF and Ogg Vorbis to stereo f32 |
| `crates/deck` | Transport (play/pause, seek, booth-player style CUE, CUP) with declick and cubic resampling |
| `crates/engine` | Audio output via cpal (CoreAudio, WASAPI or ALSA; 256 frames), lock-free commands, triple-buffered state, xrun and load counters |
| `crates/analysis` | Transients, BPM and beatgrid, key and EBU R128 loudness |
| `crates/stretch`, `crates/mixer`, `crates/sync` | Keylock (Signalsmith Stretch), mixer (EQ, filters, limiter) and master clock |
| `crates/fx`, `crates/dsp` | Beat-synced effects and DSP building blocks |
| `crates/library` | SQLite library: import, own export format (`.fades`), search, playlists, smartlists |
| `crates/control` | MIDI and keyboard mappings, MIDI learn, mapping scripts (Rhai), native HID drivers behind a trait (`control::controller`) |
| `crates/timecode` | Timecode record and CD decoder: pitch, direction and position from a stereo input. GPL-3.0-only (see `NOTICE`) |
| `crates/usb` | USB export: the libraries, analysis files and covers DJ players read from a key (parts under MIT, see `NOTICE`) |
| `crates/dn2` | An Overbridge box as a deck, its audio taken over USB by Fades itself: the box table, the USB audio stream into a shared ring, the Digitone II's clock, four track groups and cue mix, and the Wishes USB mode keeper. GPL-3.0-or-later; the author's own files also AGPL-3.0-or-later (see `NOTICE`) |
| `crates/app` | The egui application |
| `crates/shared` | The macOS and Windows apps' program and the library with the app's code it shares with add-ons in files of their own (`shared.sh` in `packaging/macos` and `packaging/windows`) |

## Checks

CI (`.github/workflows/check.yml`) runs `scripts/check.sh` on macOS, Windows
and Linux (on Windows, with Git for Windows' bash). Run it before sending a
pull request:

```sh
scripts/check.sh                                                          # fmt + clippy -D warnings + tests
cargo run --release -p fades-engine --example soak -- --seconds 3600    # xruns/latency
cargo run --release -p fades-engine --example cpu                       # worst-case CPU
cargo run --release -p fades-library --example nml -- import COPY.nml library.sqlite
```

Tests against real data are opt-in. Always use copies, never the originals:

```sh
cp "<your collection folder>/collection.nml" /tmp/collection.nml
FADES_NML=/tmp/collection.nml scripts/check.sh
```

After a change to the USB export, open its keys with readers other people wrote
(needs uv, cmake and ffmpeg; about a minute):

```sh
crates/usb/readers/check.py
```

Real user data is never committed; `tests/fixtures/` only holds synthetic
files.

## Practices

- **No duplication**: anything repeated goes into a shared function or type in
  the crate that owns it (e.g. `Grid::beats_in`, `analysis::stft::Stft`,
  `library::paths::names_from_file_name`, `control::deck_letter`).
- **Encapsulation**: rules live in pure functions outside the UI
  (`app/src/track_store.rs`, `columns::ColumnLayout`); egui views only draw and
  send commands. Each piece of data has a single source of truth (the
  configuration lives in `Settings`, not in copies inside `App`).
- **Tests**: every new rule gets a test next to its code (a `tests` module at
  the end of the file or the crate's `tests.rs`). DSP/analysis refactors are
  checked bit for bit against the previous output.
  - Whatever sits behind a dialog goes in its own function, so it can be
    tested.
  - The wiring between pieces (a mapped action reaching the deck, a cue
    reaching the browser…) is tested with the whole app:
    `app/src/app/tests.rs`. `App::offline()` uses default settings, an
    in-memory library and an engine without a sound card (`Engine::offline`,
    the test renders). It does not write to disk or open controllers.
- **Tolerant persistence**: settings and mappings are read field by field; an
  unreadable value falls back to its default, is logged, and a `.bak` copy is
  saved before rewriting. Saved formats accept earlier versions.
- **Own formats only**: Fades reads other applications' files to import
  them, but everything it writes uses its own formats.
- **Lints**: clippy `pedantic` with `-D warnings`; every `#[allow]` states its
  reason and is removed once it is no longer needed.
- **Interface**: follow the visual rules in [docs/design.md](docs/design.md).
  The `ui_scan` test counts the ways views bypass the toolkit and the theme
  and fails when a count rises above `crates/app/src/ui_scan_baseline.txt`:
  new controls go through `toolkit`, no literal sizes or colours in views,
  one palette (`Theme`; `toolkit::Palette` derives from it), text colour via
  `toolkit::ink`. After removing violations, refresh the baseline with
  `UI_SCAN_WRITE=1 cargo test -p fades-app ui_scan`; it may only shrink.

## Releases

Only a release tag publishes installers (`.github/workflows/release.yml`):

- `vX.Y.Z` (`v0.1.0`, `v1.1.0`): release, marked as latest.
- `vX.Y.Z-<suffix>` (`v0.1.0-beta1`): pre-release, never latest.

`X.Y.Z` must match the workspace version (`Cargo.toml`); otherwise nothing is
published. The release goes out once the packages for all three systems are
ready and the checks of its commit have passed (`scripts/wait-for-checks.sh`).

`scripts/release.sh` sets the workspace version, commits it, tags and, after
asking, pushes `main` and the tag:

```sh
scripts/release.sh 0.1.0-beta1
```
