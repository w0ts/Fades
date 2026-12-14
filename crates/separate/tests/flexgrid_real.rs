//! The beat grid rule on real music, opt-in: for each track of a library
//! copy, the grid the library holds against the grid the rule chooses
//! (`fades_analysis::flexgrid::choose`), with the onsets of the mix and,
//! where the track has stems, of its drum stem. Every grid is measured on
//! the mix's onsets. Reads the library copy, the audio and stem files;
//! writes nothing.
//!
//! ```text
//! FADES_FLEXGRID_LIBRARY=/path/to/a/copy/library.sqlite \
//! FADES_FLEXGRID_MODEL=/path/to/beat_this_final0.onnx \
//! FADES_FLEXGRID_STEMS="/path/to/stem-cache:/path/to/Stems" \
//! FADES_FLEXGRID_TRACKS="drift=61,256;tempo=88" ORT_DYLIB_PATH=/path/to/libonnxruntime.dylib \
//! nice -n 19 cargo test --release -p fades-separate --test flexgrid_real -- --ignored --nocapture
//! ```
//!
//! `FADES_FLEXGRID_TRACKS`: groups of library ids, `name=id,id;name=id`.

mod flexgrid_common;

use fades_analysis::flexgrid::{self, Choice, Flux, Kept};
use fades_analysis::onset;
use fades_formats::tempo::{Beats, TempoMap};
use flexgrid_common::{Heard, Setup, env};

/// `name=id,id;name=id` as (group, id) pairs.
fn groups(spec: &str) -> Vec<(String, i64)> {
    spec.split(';')
        .filter_map(|g| g.split_once('='))
        .flat_map(|(name, ids)| {
            ids.split(',')
                .filter_map(|id| id.trim().parse().ok())
                .map(move |id| (name.trim().to_owned(), id))
        })
        .collect()
}

fn ms(v: f64) -> String {
    format!("{:.1}", v * 1e3)
}

fn opt_ms(v: Option<f64>) -> String {
    v.map_or_else(|| "-".into(), ms)
}

/// Where the new grid's bar one falls in the old grid's bars (beats 0 to
/// 3), at the first new downbeat after half a minute, when both count the
/// same beats; and the median offset of the new grid's beats from the old
/// grid's lines over the first minute, ms.
fn against_old(old: &TempoMap, new: &TempoMap) -> (String, String) {
    let ratio = old.period_at(30.0) / new.period_at(30.0);
    if (ratio - 1.0).abs() > 0.03 {
        return (format!("x{ratio:.2}"), "-".into());
    }
    let bar_one = new.beats_in(30.0, 400.0).find(|&(_, bar)| bar).map_or_else(
        || "-".into(),
        |(t, _)| old.beat_at(t).round().rem_euclid(4.0).to_string(),
    );
    let mut offs: Vec<f64> = new
        .beats_in(0.0, 60.0)
        .map(|(t, _)| old.offset_from_beat(t))
        .collect();
    offs.sort_by(f64::total_cmp);
    let phase = offs
        .get(offs.len() / 2)
        .map_or_else(|| "-".into(), |&v| ms(v));
    (bar_one, phase)
}

/// Drift from the first to the last minute and the spread of `grid`, on
/// the mix's onsets, ms.
fn on_mix(grid: &TempoMap, flux: &Flux, duration: f64) -> (String, String) {
    let curve = flux.curve();
    let drift = flexgrid::drift(&flexgrid::offsets(grid, &curve), duration)
        .map_or_else(|| "-".into(), |d| ms(d.last_s - d.first_s));
    (drift, opt_ms(flexgrid::spread(grid, &curve)))
}

fn source(choice: &Result<Choice, Kept>) -> String {
    match choice {
        Ok(c) => {
            let stretches = c.stretches.as_ref().map_or_else(String::new, |j| {
                let map = &j.grid.map;
                let bpms: Vec<String> = (0..map.anchors().len())
                    .map(|i| {
                        format!(
                            "{:.0}s:{:.1}",
                            map.anchors()[i].time_s,
                            60.0 / map.period_from(i)
                        )
                    })
                    .collect();
                format!(
                    " [stretches {}: spread {}, rms {} ms, bpm {}]",
                    j.grid.segments,
                    opt_ms(j.spread_s),
                    ms(j.grid.rms_s),
                    bpms.join("/")
                )
            });
            let moved = c
                .phase_moved
                .map_or_else(String::new, |by| format!(" moved {by:+.2} beat"));
            format!("{:?}{stretches}{moved}", c.source)
        }
        Err(Kept::TooFewBeats { found }) => format!("kept: {found} beats"),
        Err(Kept::Loose {
            steady, flexible, ..
        }) => {
            let flexible = flexible.map_or_else(String::new, |(rms, on)| {
                format!(", flexible rms {} ms {:.0}% on", ms(rms), 100.0 * on)
            });
            format!(
                "kept: steady rms {} ms {:.0}% on{flexible}",
                ms(steady.0),
                100.0 * steady.1
            )
        }
    }
}

fn print_header() {
    println!(
        "group\tid\tonsets\tdur_s\told_bpm\tnew_bpm\tsource\tflex_segments\tsegments\t\
         downbeat_share\tbar_one_in_old\tphase_ms\ttoday_spread\tsteady_spread\tflex_spread\t\
         old_drift\tnew_drift\told_spread_mix\tnew_spread_mix\tsteady_rms\tflex_rms\t\
         model_ms\ttitle"
    );
}

/// One printed row: `heard`'s grids with the onsets of `onsets`.
fn row(
    group: &str,
    id: i64,
    onsets: &str,
    heard: &Heard,
    result: &Result<Choice, Kept>,
    flux: &Flux,
) {
    let choice = result.as_ref().ok();
    let duration = heard.track.duration_s();
    let new = heard.new_grid(choice);
    let (bar_one, phase) = against_old(&heard.today, &new);
    let (old_drift, old_spread) = on_mix(&heard.today, flux, duration);
    let (new_drift, new_spread) = on_mix(&new, flux, duration);
    let flexible = choice.and_then(|c| c.flexible.as_ref());
    println!(
        "{group}\t{id}\t{onsets}\t{duration:.0}\t{:.3}\t{:.3}\t{}\t{}\t{}\t{}\t{bar_one}\t{phase}\t\
         {}\t{}\t{}\t{old_drift}\t{new_drift}\t{old_spread}\t{new_spread}\t{}\t{}\t{:.0}\t{}",
        heard.today.main_bpm(duration),
        new.main_bpm(duration),
        source(result),
        flexible.map_or(1, |f| f.grid.segments),
        new.anchors().len(),
        choice.map_or_else(
            || "-".into(),
            |c| format!("{:.2}", c.steady.grid.downbeat_share)
        ),
        opt_ms(choice.and_then(|c| c.today_spread_s)),
        opt_ms(choice.and_then(|c| c.steady.spread_s)),
        opt_ms(flexible.and_then(|f| f.spread_s)),
        choice.map_or_else(|| "-".into(), |c| ms(c.steady.grid.rms_s)),
        opt_ms(flexible.map(|f| f.grid.rms_s)),
        heard.model_ms,
        heard.title(),
    );
}

#[test]
#[ignore = "needs FADES_FLEXGRID_LIBRARY, _MODEL, _TRACKS and ORT_DYLIB_PATH"]
fn beat_grids_on_real_music() {
    let mut setup = Setup::from_env();
    print_header();
    for (group, id) in groups(&env("FADES_FLEXGRID_TRACKS")) {
        let heard = match Heard::new(&mut setup, id) {
            Ok(h) => h,
            Err(e) => {
                println!("{group}\t{id}\t{e}");
                continue;
            }
        };
        let flux = Flux::new(&onset::envelopes(&heard.mono));
        row(&group, id, "mix", &heard, &heard.choice(false), &flux);
        if heard.drums.is_some() {
            row(&group, id, "drums", &heard, &heard.choice(true), &flux);
        }
    }
}
