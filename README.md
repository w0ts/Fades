# Fades

> ## [→ w0ts.github.io/Fades](https://w0ts.github.io/Fades/)
> **What Fades is, how to install and use it, the controllers it supports: on the site.**
> This README is for developers.

Fades is a DJ app for macOS, Windows and Linux, written in Rust (egui/eframe), GPL-3.0
(Fades' own code GPL-3.0-or-later; includes a GPL-3.0-only timecode decoder).

The app was called Backspn before. It still reads what that name left behind: on the first start that finds no `Fades`
data folder but a `Backspn` one beside it, it copies that folder once and leaves the old one as it was; files with the
earlier extensions (`.backspn`, `.bsmap`, `.bsctl`, `.bskit`, `.bstem`) still open, and every `FADES_*` environment
variable is also read under its earlier `BACKSPN_*` name (`crates/formats/src/env.rs`).

## Building

Stable Rust ([rustup](https://rustup.rs); `rust-toolchain.toml` pins the channel and adds clippy and rustfmt), CMake
and a C/C++ compiler with libclang.

- **macOS**: the Xcode command line tools and `brew install cmake`.
- **Windows**: Visual Studio Build Tools (C++), CMake and LLVM.
- **Linux** (Debian/Ubuntu):
  ```sh
  sudo apt install build-essential cmake pkg-config libclang-dev libasound2-dev \
    libudev-dev libxkbcommon-dev libwayland-dev libgl1-mesa-dev libx11-dev
  ```

Then:

```sh
git clone https://github.com/w0ts/Fades
cd Fades
cargo run --release -p fades-app             # optionally pass up to 4 audio files to load
```

Stem separation loads ONNX Runtime from a library next to the binary. Fetch it once, checked by SHA-256, with
`packaging/<macos|windows|linux>/onnxruntime.sh target/release` (or point `ORT_DYLIB_PATH` at a copy).
`packaging/windows/runtime.sh` adds the Visual C++ runtime the Windows installer ships beside it.

On Linux, HID controllers and controller screens need the udev rules without `sudo`: `sudo cp
packaging/linux/99-fades.rules /etc/udev/rules.d/ && sudo udevadm control --reload && sudo udevadm trigger` (the `.deb`
installs them itself).

## Layout

| Path | What |
|---|---|
| `crates/` | The workspace: one crate per part (engine, deck, mixer, fx, analysis, library, control, app…). What each one does: [CONTRIBUTING.md](CONTRIBUTING.md#workspace) |
| `crates/control/profiles/` | MIDI controller profiles, one folder per manufacturer, with the notice for profiles adapted from other projects |
| `packaging/` | Per system: ONNX Runtime and runtime scripts, macOS bundle, signing and disk image, Linux udev rules |
| `scripts/` | `check.sh` (the checks), `release.sh`, and the scripts that build the stem and similarity model files |
| `web/`, `site.json` | The user site, laid out by the shared w0ts site builder and published by `.github/workflows/pages.yml` |
| `site/` | An earlier Astro site, not published from here |
| `docs/design.md` | The visual rules of the interface |
| `tests/fixtures/` | Synthetic test files only: no real user data is ever committed |

## Checks

```sh
scripts/check.sh            # cargo fmt --check, clippy (pedantic, -D warnings), tests
```

CI runs it on macOS, Windows and Linux (`.github/workflows/check.yml`). Practices, benchmarks and examples (soak,
worst-case CPU, collection import) are in [CONTRIBUTING.md](CONTRIBUTING.md).

## Environment variables

Every variable is also read under the earlier `BACKSPN_` prefix.

| Variable | What it does |
|---|---|
| `FADES_SETTINGS` | Another `settings.json`; the window state, kits, models and logs go next to it |
| `FADES_LIBRARY` | Another `library.sqlite`; covers and backups go next to it |
| `FADES_MAPPINGS` | Another `mappings.json` |
| `FADES_NO_UPDATE_CHECK` | No check for a newer release at start (development builds) |
| `ORT_DYLIB_PATH` | The ONNX Runtime library to load instead of the one next to the binary |
| `FADES_SNAPSHOT=<file.png>` | Opens without taking the focus, saves a picture of the window once it has settled, and quits. `FADES_SNAPSHOT_FRAMES` (frames to wait), `FADES_SNAPSHOT_PREFS` (with Preferences open), `FADES_SNAPSHOT_MATCHES` (the list as next-track matches; `=stats` with their Stats page) |
| `FADES_GALLERY=1` | Opens the gallery of every interface piece (`crates/app/src/toolkit/`) |
| `FADES_SCREEN_PREVIEW` | Draws the controller screens without a controller attached |
| `FADES_CONTROL_TRACE` | Prints every decoded control of a raw-USB controller to stderr |
| `FADES_VERSION` | Set at build time by the release workflow: the version the app shows |

Without the real-data variables the opt-in tests are skipped. Point them only at **copies**, never at the originals:

| Variable | Test data |
|---|---|
| `FADES_NML`, `FADES_TRANSIENTS` | A copy of a collection file, a transients folder (`scripts/check.sh` then also runs the `--ignored` tests) |
| `FADES_TSI`, `FADES_MAPPINGS_COPY` | A copy of an imported controller mapping file, of a `mappings.json` |
| `FADES_HISTORY` | A copy of a history playlist file |
| `FADES_STEM_MODEL`, `FADES_STEM_AUDIO`, `FADES_STEM_FILES` | The separation model, a track to split, a folder of stem files |
| `FADES_SCREEN_SNAPSHOT` | A folder to write the controller screen pictures into |

```sh
cp "<your collection folder>/collection.nml" /tmp/collection.nml
FADES_NML=/tmp/collection.nml scripts/check.sh
```

To try the app without touching real data, point `FADES_SETTINGS`, `FADES_LIBRARY` and `FADES_MAPPINGS` at other
files.

## Releases

`scripts/release.sh X.Y.Z[-suffix]` sets the workspace version, commits, tags and, after asking, pushes `main` and the
tag. The tag `vX.Y.Z` must match the version in `Cargo.toml`; a `-suffix` makes a pre-release. The tag starts
`.github/workflows/release.yml`, which builds a universal `.dmg` (signed and notarised when the repository's secrets
are set), a Windows installer (`.exe`), a `.deb` and an AppImage, and publishes them. `.github/workflows/windows-smoke.yml`
installs a published Windows build on a clean runner and checks that it starts. The product name and the bundle
identifier live only in `crates/app/Cargo.toml` (`[package.metadata.packager]`).

## Contributing

Bug reports, controller profiles and pull requests are welcome: [Issues](https://github.com/w0ts/Fades/issues). Read
[CONTRIBUTING.md](CONTRIBUTING.md) and [AGENTS.md](AGENTS.md) first (real-time audio rules, own formats only, tolerant
persistence, tests next to the code), and [docs/design.md](docs/design.md) for the interface.

## Licence

Copyright (C) 2026 Xavier Rincón.

Fades is free software: you can redistribute it and/or modify it under the terms of the GNU General Public License as
published by the Free Software Foundation, either version 3 of the License, or (at your option) any later version
(`GPL-3.0-or-later`). It is distributed without any warranty. Full text in [`LICENSE`](LICENSE).

The timecode decoder (`crates/timecode`) is under the GPL-3.0 only (version 3, without the "or later" option),
with its own copyright notices kept (see [`NOTICE`](NOTICE)). A build of Fades that contains it is therefore distributed
under the GPL-3.0 (`GPL-3.0-only`).

The Fades name and logo (`crates/app/icon/`) identify this project and are not covered by the code licence.
Third-party components keep their own licences: the Inter, Geist Mono, Noto Sans Symbols 2 and Noto Emoji fonts are under the SIL Open Font License 1.1
(`crates/app/fonts/OFL-*.txt`), and every Rust dependency is under a licence compatible with the GPL-3.0 (MIT,
Apache-2.0, MPL-2.0, BSD, ISC, Zlib, Unicode-3.0…). Controller names are trademarks of their owners, used only to
identify the hardware.
