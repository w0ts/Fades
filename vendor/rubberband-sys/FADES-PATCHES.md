# Fades changes to the vendored Rubber Band 4.0 (R3 engine)

All patches are exact: the output is bit for bit the output of the unpatched
source (macOS arm64, release). `crates/stretch/tests/fine_bit_exact.rs` and the
golden hashes of `crates/deck/tests/bit_exact.rs` hold them to it. Every changed
place carries a `FADES PATCH n` comment, so an upstream update can be redone from
this list. The licence headers are untouched; the one new file says it is ours.

- `build.rs`: `rerun-if-changed` covers the whole `rubberband/` tree (before, a
  change to a header did not rebuild the C++, because only `RubberBandSingle.cpp`
  was watched).
- **Patch 1**, `src/common/VectorOpsComplex.h`: `v_polar_to_cartesian` with vDSP
  makes one `vvsincos` call for the whole array (it called it once per bin with a
  count of 1). Same function, same per-element result.
- **Patch 2**, `src/common/FadesMedian.h` (new) and `src/finer/BinClassifier.h`: the
  classifier's medians (9 values per bin horizontally, 10 across the bins
  vertically) by sorting networks (19 and 26 compare-exchanges, checked with the
  0-1 principle) over whole rows of bins, in place of the sorted-window insertion
  of `MovingMedian`. A median is a selection, so the values are the same; NaN
  counts as 0 as in `MovingMedian::push` (without its warning on `cerr`). Other
  filter lengths use the original classes.
- **Patch 3**, `src/finer/Peak.h`: the peak test is made for all bins at once, one
  neighbour distance at a time with p known at compile time (vector code, no
  data-dependent branches). (Its run-by-run fill of the nearest peaks is replaced
  by patch 8.)
- **Patch 4**, `src/common/HistogramFilter.h`: the modal filter of at most 4
  values and a window of at most 32 (the bin segmenter's: 3 and 18) on local
  arrays, with the same state changes, `m_mode` (which survives `reset()`)
  included.
- **Patch 5**, `src/common/FadesSlidingBuffer.h` (new), `src/finer/R3Stretcher.h`
  and `.cpp`: the synthesis accumulators slide along a buffer twice their length
  instead of shifting all their values down by a hop after every hop (a memmove of
  three times 4096 doubles per channel and hop); the live values move back to the
  front only when the window reaches the end. Same values, less memory traffic.
- **Patch 6**, `src/common/FFT.h` and `.cpp`, `R3Stretcher.cpp`: on the vDSP path
  the forward transform runs in the caller's real and imaginary arrays and the
  synthesis inverse in the scale's own (`inverseOverwritingInput`, which they no
  longer need afterwards), not in the FFT's packing buffers followed by copies.
  Same vDSP calls on the same values.
- **Patch 7**, `src/finer/PhaseAdvance.h`: each bin's frequency is computed once
  (same expression) instead of per bin and per hop.
- **Patch 8**, `src/finer/Peak.h`: the nearest peak of every bin in two scans with
  selects (last peak at or before, first at or after, the nearer, the later on a
  tie), not short data-dependent loops between peaks.
- **Patch 9**, `src/finer/PhaseAdvance.h`: the guided phase advance walks the bins
  in runs over which every range test (phase reset, kick, high unlocked, channel
  lock, phase-lock band) has the same answer. The runs are found with the same
  comparisons on the same bin frequencies (they grow with the bin, so each range is
  one run of bins); each run then does the same per-bin work as before.
- **Patch 10**, `src/common/FFT.h` and `.cpp`, `src/common/Window.h`,
  `R3Stretcher.cpp`: the analysis window, the FFT shift and the split into the
  transform's even and odd inputs in one pass straight into the real and imaginary
  arrays (`forwardWindowedShifted`; other FFT implementations keep the old three
  steps). Every value is the same product as before.

Checked against the original code with random inputs (outside the repo, 3 million
medians, 20 000 peak searches, 18 000 modal filters, bits compared); patch 8 against patch 3 on 27.7 million
bins (random ranges, p 1-7, ties forced). Patches 5-10 hold the hashes of
`fine_bit_exact.rs`, of `crates/deck/tests/bit_exact.rs` and of the
`fine_bench` example on a real mix at tempos 0.8, 1, 1.0734 and 1.25. The
`float` internals and other options are not here: they change the sound and are
in `docs/audio-performance.md`, "Fine keylock optimisation".
