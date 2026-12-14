//! Click files for listening to the beat grid rule, opt-in: for each
//! track, an excerpt with the music on both sides, the clicks of the grid
//! the library holds on the left and of the grid the rule chooses on the
//! right (bar ones higher). Written as raw stereo 32-bit floats at the
//! track's rate (`<id>.f32`), for an encoder to turn into a listening
//! file. Reads the library copy and the audio; writes only into
//! `FADES_FLEXGRID_CLICKS`.
//!
//! ```text
//! FADES_FLEXGRID_LIBRARY=… FADES_FLEXGRID_MODEL=… ORT_DYLIB_PATH=… \
//! FADES_FLEXGRID_CLICKS=/path/to/out FADES_FLEXGRID_EXCERPTS="228=60;841=30" \
//! nice -n 19 cargo test --release -p fades-separate --test flexgrid_clicks -- --ignored --nocapture
//! ```
//!
//! `FADES_FLEXGRID_EXCERPTS`: `id=start_s` pairs; each excerpt lasts
//! [`LENGTH_S`]. With `FADES_FLEXGRID_DRUMS` set, the rule takes its
//! onsets from the drum stem where there is one.

mod flexgrid_common;

use std::path::PathBuf;

use fades_formats::tempo::{Beats, TempoMap};
use flexgrid_common::{Heard, Setup, env};

const LENGTH_S: f64 = 55.0;
/// The music's level under the clicks.
const MUSIC: f32 = 0.5;
const CLICK: f32 = 0.35;
const CLICK_S: f64 = 0.02;
const BEAT_HZ: f64 = 1500.0;
const BAR_HZ: f64 = 3000.0;

/// Adds the clicks of `grid` from `start_s` to channel `side` of `out`
/// (stereo at `rate`).
fn clicks(out: &mut [f32], rate: f64, side: usize, grid: &TempoMap, start_s: f64) {
    let frames = out.len() / 2;
    for (t, bar) in grid.beats_in(start_s, start_s + frames as f64 / rate) {
        let hz = if bar { BAR_HZ } else { BEAT_HZ };
        let first = ((t - start_s) * rate).round() as usize;
        for k in 0..(CLICK_S * rate) as usize {
            let Some(frame) = out.get_mut(2 * (first + k) + side) else {
                break;
            };
            let s = k as f64 / rate;
            let wave = (std::f64::consts::TAU * hz * s).sin() * (-s / (CLICK_S / 4.0)).exp();
            *frame += CLICK * wave as f32;
        }
    }
}

#[test]
#[ignore = "needs FADES_FLEXGRID_LIBRARY, _MODEL, _CLICKS, _EXCERPTS and ORT_DYLIB_PATH"]
fn click_files() {
    let mut setup = Setup::from_env();
    let dir = PathBuf::from(env("FADES_FLEXGRID_CLICKS"));
    let drums = std::env::var_os("FADES_FLEXGRID_DRUMS").is_some();
    for spec in env("FADES_FLEXGRID_EXCERPTS").split(';') {
        let Some((id, start)) = spec.split_once('=') else {
            continue;
        };
        let (id, start_s): (i64, f64) = (
            id.trim().parse().expect("id"),
            start.parse().expect("start"),
        );
        let heard = Heard::new(&mut setup, id).expect("track");
        let choice = heard.choice(drums);
        let new = heard.new_grid(choice.as_ref().ok());
        let rate = f64::from(heard.track.sample_rate());
        let first = (start_s * rate) as usize;
        let frames = ((LENGTH_S * rate) as usize).min(heard.track.frames().saturating_sub(first));
        let mut out = Vec::with_capacity(2 * frames);
        for i in first..first + frames {
            let [l, r] = heard.track.frame(i as isize);
            let mid = MUSIC * l.midpoint(r);
            out.extend([mid, mid]);
        }
        clicks(&mut out, rate, 0, &heard.today, start_s);
        clicks(&mut out, rate, 1, &new, start_s);
        let bytes: Vec<u8> = out.iter().flat_map(|v| v.to_le_bytes()).collect();
        std::fs::write(dir.join(format!("{id}.f32")), bytes).expect("write");
        println!(
            "{id}\t{rate}\t{start_s}\t{:.3}\t{:.3}\t{:?}\t{:.0} ms\t{}\t{:?}",
            heard.today.main_bpm(heard.track.duration_s()),
            new.main_bpm(heard.track.duration_s()),
            choice.map(|c| c.source),
            heard.model_ms,
            heard.title(),
            new.anchors()
        );
    }
}
