# Fades changes to the vendored signalsmith-stretch 0.1.3

- `Cargo.toml`: dev-dependencies and examples dropped; feature `accelerate` added (experiment).
- `build.rs`: `FADES_SS_CXXFLAGS` env hook and the `accelerate` feature (define + link Accelerate).
- C++ headers: only the rotation table below.
- `src/wrapper.{h,cpp}`, `src/lib.rs`: `Stretch::configured(channels, block, interval, split)` (experiments with `splitComputation`).
- `src/wrapper.cpp`: `FADES_STEP_PROFILE` block (per-step timing, off unless that macro is defined).
- `signalsmith-stretch.h`: the bin rotations of `processSpectrum` (a dependent complex-multiply chain, identical for every channel and spectrum) are built once in `configure` and applied as independent products. Same operations and bits (hash tests); saves about 9 us of a 200 us spectrum.
- `signalsmith-stretch.h`, `src/wrapper.{h,cpp}`, `src/lib.rs`: `Stretch::is_silent()` (reads `silenceCounter >= 2*blockSamples`, no behaviour change): the stagger of Light needs to know when a stretcher leaves its silent mode, because that restarts its grid of spectra.
