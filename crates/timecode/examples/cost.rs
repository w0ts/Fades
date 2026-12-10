// SPDX-License-Identifier: GPL-3.0-only
//
// Part of the timecode crate (see src/lib.rs): GPL-3.0-only.
//
// The decoder's CPU cost, without and with the upsampling front end, on a
// synthetic record at 44.1 kHz:
//
//     cargo run --release -p fades-timecode --example cost

use std::sync::Arc;
use std::time::Instant;

use fades_timecode::{Config, Format, Generator, Table, Timecoder, Upsample};

fn main() {
    let rate = 44_100u32;
    let format = Format::TraktorA;
    let table = Arc::new(Table::build(format));
    let seconds = 60usize;
    let generator = Generator::new(format, 1000, 1000 + 2000 * 2 * seconds as u32);
    let (left, right): (Vec<f32>, Vec<f32>) = (0..rate as usize * seconds)
        .map(|n| generator.frame(2000.0 + n as f64 * 2000.0 * 1.08 / f64::from(rate)))
        .unzip();
    for upsample in [Upsample::Off, Upsample::Twice, Upsample::Four] {
        let mut config = Config::new(rate);
        config.upsample = upsample;
        let mut decoder = Timecoder::new(Arc::clone(&table), config);
        let started = Instant::now();
        let mut locked = 0usize;
        let blocks = left.len() / 256;
        for (l, r) in left
            .as_chunks::<256>()
            .0
            .iter()
            .zip(right.as_chunks::<256>().0)
        {
            locked += usize::from(decoder.process(l, r).position.is_some());
        }
        let elapsed = started.elapsed().as_secs_f64();
        println!(
            "{upsample:?}: {seconds} s of input in {:.1} ms = {:.3} % of one core per deck; locked {:.1} % of blocks",
            elapsed * 1e3,
            100.0 * elapsed / seconds as f64,
            100.0 * locked as f64 / blocks as f64
        );
    }
}
