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
  data-dependent branches), and the nearest peak is filled run by run between the
  peaks when the next-peak output is not wanted.
- **Patch 4**, `src/common/HistogramFilter.h`: the modal filter of at most 4
  values and a window of at most 32 (the bin segmenter's: 3 and 18) on local
  arrays, with the same state changes, `m_mode` (which survives `reset()`)
  included.

Checked against the original code with random inputs (outside the repo, 3 million
medians, 20 000 peak searches, 18 000 modal filters, bits compared). The
`float` internals and other options are not here: they change the sound and are
in `docs/audio-performance.md`, "Fine keylock optimisation".
