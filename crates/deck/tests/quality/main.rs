//! Objective audio-quality checks through a real `Deck`, on synthetic
//! signals. Numbers are printed in every case; run the slow ones with
//! `cargo test --release -p fades-deck --test quality -- --ignored --nocapture`.

mod common;
mod keylock;
mod resample;
