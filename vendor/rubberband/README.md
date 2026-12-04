# rubberband-rs

Vendored copy of the `rubberband` crate 0.1.5 (GPL-2.0-or-later, see
`LICENSE`), used by Fades's Fine keylock engine. One change: `process`
and `retrieve` keep the channel pointers on the stack instead of allocating
a `Vec` on every call, so they can run in the audio callback.

Rust bindings for [Rubber Band Library](https://breakfastquay.com/rubberband/). This crate supports Rubber Band Library v4.0.0.

## Dependencies

Rubber Band Library does not need to be installed on the system. The library will be built by the included `rubberband-sys` crate, which uses [`bindgen`](https://github.com/rust-lang/rust-bindgen). Therefore, Clang 9.0 or greater is required.
