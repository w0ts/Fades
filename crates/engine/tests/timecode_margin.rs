//! Opt-in measure of the sync margin on a recording of a timecode record
//! played steadily (the recording is only read, never committed):
//!
//!     FADES_TIMECODE_WAV=/path/to/recording.wav FADES_TIMECODE_CHANNELS=2,3 \
//!     FADES_TIMECODE_FORMAT=traktor_a \
//!         cargo test --release -p fades-engine --test timecode_margin -- --ignored --nocapture
//!
//! Prints the distribution of the 50 ms speed against the band's own
//! anchor (the engine's band function) while the record plays, apart for
//! the first seconds after each start, and how many times the band would
//! have followed with the default margin.

#[path = "../../timecode/tests/wav/mod.rs"]
mod wav;

use std::sync::Arc;

use fades_engine::timecode::band::{Band, Margin, Verdict, band};
use fades_engine::timecode::{DecoderConfig, Format, Table};

const BLOCK: usize = 256;
/// Seconds after a start counted apart.
const START_S: f64 = 5.0;

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    let at = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[at]
}

#[test]
#[ignore = "needs a recording: FADES_TIMECODE_WAV=/path/to/recording.wav"]
fn measures_the_margin_on_a_recording() {
    let Ok(path) = std::env::var("FADES_TIMECODE_WAV") else {
        eprintln!("FADES_TIMECODE_WAV is not set");
        return;
    };
    let picks = wav::channels_from_env("FADES_TIMECODE_CHANNELS");
    let format = std::env::var("FADES_TIMECODE_FORMAT")
        .ok()
        .and_then(|n| Format::from_name(&n))
        .unwrap_or(Format::TraktorA);
    let wav = wav::read_wav(&std::fs::read(&path).expect("read the recording"), &picks);
    let table = Arc::new(Table::build(format));
    let mut decoder = fades_timecode::Timecoder::new(table, DecoderConfig::new(wav.rate));
    let dt = BLOCK as f64 / f64::from(wav.rate);
    let margin = Margin::default();
    let (mut steady, mut starting) = (Vec::new(), Vec::new());
    let (mut b, mut rolling_s, mut follows, mut following) = (Band::default(), 0.0, 0, false);
    let (left, right) = (&wav.channels[0], &wav.channels[1]);
    let mut past_safe = false;
    for (l, r) in left
        .as_chunks::<BLOCK>()
        .0
        .iter()
        .zip(right.as_chunks::<BLOCK>().0)
    {
        let out = decoder.process(l, r);
        // The playing area only (the end groove loops); the lock may drop
        // for a block, the speed counts all the same.
        if let Some(p) = out.position {
            past_safe = p.past_safe;
        }
        let rolling = !past_safe && out.since_last_bit < 0.01 && (0.5..2.0).contains(&out.pitch);
        if !rolling {
            (b, rolling_s, following) = (Band::default(), 0.0, false);
            continue;
        }
        rolling_s += dt;
        let verdict;
        (b, verdict) = band(b, out.pitch, dt, &margin);
        let follow = matches!(verdict, Verdict::Follow(_));
        follows += usize::from(follow && !following);
        following = follow;
        if let Some(d) = b.deviation() {
            if rolling_s < START_S {
                starting.push(d.abs());
            } else {
                steady.push(d.abs());
            }
        }
    }
    for list in [&mut steady, &mut starting] {
        list.sort_by(f64::total_cmp);
    }
    let pct = |v: &[f64], p| percentile(v, p) * 100.0;
    println!(
        "{path}: {:.0} s steady: |speed / anchor - 1| 50 % {:.4} %, 99 % {:.4} %, 99.9 % {:.4} %, max {:.4} %",
        steady.len() as f64 * dt,
        pct(&steady, 0.5),
        pct(&steady, 0.99),
        pct(&steady, 0.999),
        pct(&steady, 1.0),
    );
    println!(
        "    first {START_S} s after starts ({:.0} s): 99 % {:.4} %, 99.9 % {:.4} %, max {:.4} %",
        starting.len() as f64 * dt,
        pct(&starting, 0.99),
        pct(&starting, 0.999),
        pct(&starting, 1.0),
    );
    println!(
        "    margin out {:.3} % / in {:.3} %: followed {follows} times",
        margin.out * 100.0,
        margin.inside * 100.0
    );
}
