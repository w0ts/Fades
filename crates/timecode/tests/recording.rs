// SPDX-License-Identifier: GPL-3.0-only
//
// Opt-in check of the decoder against a real recording of a timecode
// record. Part of the timecode crate (see src/lib.rs): GPL-3.0-only.
//
//     FADES_TIMECODE_WAV=/path/to/recording.wav FADES_TIMECODE_CHANNELS=2,3 \
//         cargo test --release -p fades-timecode --test recording -- --ignored --nocapture
//
// The recording is only read, and never committed. Options:
// - FADES_TIMECODE_CHANNELS: the left and right channels of the record
//   (0-based, default 0,1).
// - FADES_TIMECODE_FORMAT: one format's short name (default: every one).
// - FADES_TIMECODE_INVERT: 0 or 1 sets the input's polarity; unset, the
//   decoder detects it. Every run also prints the fixed polarities with
//   and without peak interpolation, for comparison.
// - FADES_TIMECODE_UPSAMPLE: 2 or 4, the decoder's upsampling front end.
// - FADES_TIMECODE_WINDOW: seconds per line of the lock-over-time table
//   (default 30).
// - FADES_TIMECODE_TRACE: print each position jump.

mod wav;

use std::sync::Arc;

use fades_timecode::{Config, Format, Table, Timecoder, Upsample};

const BLOCK: usize = 256;

/// What one decoder made of the recording.
struct Report {
    first_lock: Option<f64>,
    locked: f64,
    /// Share of locked blocks in each window of the recording.
    lock_windows: Vec<f64>,
    /// Mean pitch of each second (from 5 s on).
    windows: Vec<f64>,
    block_min: f64,
    block_max: f64,
    first_position: Option<(f64, f64)>,
    last_position: Option<(f64, f64)>,
    forwards: f64,
    inverted: f64,
    level: f64,
    /// Locked blocks whose position is more than 50 ms (timecode) away from
    /// the previous locked one moved on by the pitch.
    jumps: usize,
    /// (time, expected, read) of each jump, printed with `FADES_TIMECODE_TRACE`.
    trace: Vec<(f64, f64, f64)>,
}

fn decode(
    table: &Arc<Table>,
    config: Config,
    left: &[f32],
    right: &[f32],
    window_s: f64,
) -> Report {
    let mut decoder = Timecoder::new(table.clone(), config);
    let rate = f64::from(config.sample_rate);
    let settle = 5.0;
    let window = (rate as usize / BLOCK).max(1); // about one second of blocks
    let lock_window = ((rate * window_s) as usize / BLOCK).max(1);
    let mut report = Report {
        first_lock: None,
        locked: 0.0,
        lock_windows: Vec::new(),
        windows: Vec::new(),
        block_min: f64::INFINITY,
        block_max: f64::NEG_INFINITY,
        first_position: None,
        last_position: None,
        forwards: 0.0,
        inverted: 0.0,
        level: 0.0,
        jumps: 0,
        trace: Vec::new(),
    };
    let (mut blocks, mut after_lock, mut sum, mut in_window) = (0usize, 0usize, 0.0, 0);
    let mut locked_in_window = 0usize;
    for (l, r) in left
        .as_chunks::<BLOCK>()
        .0
        .iter()
        .zip(right.as_chunks::<BLOCK>().0)
    {
        let out = decoder.process(l, r);
        blocks += 1;
        let t = (blocks * BLOCK) as f64 / rate;
        locked_in_window += usize::from(out.position.is_some());
        if blocks.is_multiple_of(lock_window) {
            report
                .lock_windows
                .push(locked_in_window as f64 / lock_window as f64);
            locked_in_window = 0;
        }
        if let Some(p) = out.position {
            if let Some((t0, p0)) = report.last_position {
                let expected = p0 + out.pitch * config.speed * (t - t0);
                if (p.seconds + p.age - expected).abs() > 0.05 {
                    report.jumps += 1;
                    report.trace.push((t, expected, p.seconds + p.age));
                }
            }
            report.first_lock.get_or_insert(t);
            report.first_position.get_or_insert((t, p.seconds + p.age));
            report.last_position = Some((t, p.seconds + p.age));
        }
        if report.first_lock.is_some() {
            after_lock += 1;
            report.locked += f64::from(u8::from(out.position.is_some()));
        }
        report.forwards += f64::from(u8::from(out.forwards));
        report.inverted += f64::from(u8::from(out.inverted));
        report.level = out.level;
        if t >= settle {
            report.block_min = report.block_min.min(out.pitch);
            report.block_max = report.block_max.max(out.pitch);
            sum += out.pitch;
            in_window += 1;
            if in_window == window {
                report.windows.push(sum / window as f64);
                (sum, in_window) = (0.0, 0);
            }
        }
    }
    report.locked /= after_lock.max(1) as f64;
    report.forwards /= blocks.max(1) as f64;
    report.inverted /= blocks.max(1) as f64;
    report
}

fn print(name: &str, report: &Report, window_s: f64) {
    let n = report.windows.len().max(1) as f64;
    let mean = report.windows.iter().sum::<f64>() / n;
    let spread = report
        .windows
        .iter()
        .map(|w| (w - mean).powi(2))
        .sum::<f64>()
        / n;
    let spread = spread.sqrt();
    let (wmin, wmax) = report
        .windows
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &w| {
            (a.min(w), b.max(w))
        });
    let advance = match (report.first_position, report.last_position) {
        (Some((t0, p0)), Some((t1, p1))) if t1 > t0 => format!(
            "{p0:.3} s at {t0:.2} s to {p1:.3} s at {t1:.2} s, jumps {}",
            report.jumps
        ),
        _ => "-".into(),
    };
    let lock = report
        .first_lock
        .map_or_else(|| "never".into(), |t| format!("{t:.3} s"));
    println!(
        "{name:40} lock {lock:>9}  locked {:5.1} %  fwd {:5.1} %  inverted {:5.1} %  pitch {mean:.4} \
         (1 s windows {wmin:.4}..{wmax:.4}, sd {spread:.5}; blocks {:.4}..{:.4})  \
         position {advance}  level {:.3}",
        report.locked * 100.0,
        report.forwards * 100.0,
        report.inverted * 100.0,
        report.block_min,
        report.block_max,
        report.level,
    );
    let shares: Vec<String> = report
        .lock_windows
        .iter()
        .map(|s| format!("{:.0}", s * 100.0))
        .collect();
    println!("    locked % per {window_s} s: {}", shares.join(" "));
    if std::env::var_os("FADES_TIMECODE_TRACE").is_some() {
        for (t, expected, read) in &report.trace {
            println!("    jump at {t:.3} s: expected {expected:.3} s, read {read:.3} s");
        }
    }
}

fn env_number(name: &str) -> Option<f64> {
    std::env::var(name).ok().map(|v| {
        v.trim()
            .parse()
            .unwrap_or_else(|_| panic!("{name}: a number"))
    })
}

#[test]
#[ignore = "needs a recording: FADES_TIMECODE_WAV=/path/to/recording.wav"]
fn decodes_a_recording() {
    let Ok(path) = std::env::var("FADES_TIMECODE_WAV") else {
        eprintln!("FADES_TIMECODE_WAV is not set");
        return;
    };
    let picks = wav::channels_from_env("FADES_TIMECODE_CHANNELS");
    let wav = wav::read_wav(&std::fs::read(&path).expect("read the recording"), &picks);
    let upsample = match env_number("FADES_TIMECODE_UPSAMPLE").map(|f| f as u32) {
        None | Some(1) => Upsample::Off,
        Some(2) => Upsample::Twice,
        Some(4) => Upsample::Four,
        Some(f) => panic!("FADES_TIMECODE_UPSAMPLE: 1, 2 or 4, not {f}"),
    };
    let invert = env_number("FADES_TIMECODE_INVERT").map(|v| v != 0.0);
    let window_s = env_number("FADES_TIMECODE_WINDOW").unwrap_or(30.0);
    let formats: Vec<Format> = match std::env::var("FADES_TIMECODE_FORMAT") {
        Ok(name) => vec![Format::from_name(&name).expect("FADES_TIMECODE_FORMAT: a short name")],
        Err(_) => Format::ALL.to_vec(),
    };
    let (left, right) = (&wav.channels[0], &wav.channels[1]);
    let peak = |c: &[f32]| c.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    println!(
        "{} Hz, {:.1} s; peaks {:.3} / {:.3}; upsampling {upsample:?}",
        wav.rate,
        left.len() as f64 / f64::from(wav.rate),
        peak(left),
        peak(right)
    );
    let mut detector = fades_timecode::Detector::new(wav.rate);
    let frames: Vec<f32> = left.iter().zip(right).flat_map(|(&l, &r)| [l, r]).collect();
    let chunk = 512;
    let found = frames
        .chunks(2 * chunk)
        .enumerate()
        .find_map(|(i, c)| detector.feed(c).map(|d| (i, d)));
    match found {
        Some((i, d)) => println!(
            "detected {} ({} rpm, pitch {:.4}) after {:.3} s of the recording",
            d.format.definition().description,
            if d.rpm_45 { 45 } else { 33 },
            d.pitch,
            ((i + 1) * chunk) as f64 / f64::from(wav.rate)
        ),
        None => println!("no record detected"),
    }
    for format in formats {
        let table = Arc::new(Table::build(format));
        let runs: [(&str, Option<bool>, bool); 5] = [
            ("sample after, as named", Some(false), false),
            ("sample after, inverted", Some(true), false),
            ("interpolated, as named", Some(false), true),
            ("interpolated, inverted", Some(true), true),
            ("interpolated, chosen", invert, true),
        ];
        for (label, invert, interpolate) in runs {
            let mut config = Config::new(wav.rate);
            config.invert = invert;
            config.interpolate = interpolate;
            config.upsample = upsample;
            let report = decode(&table, config, left, right, window_s);
            let polarity = match invert {
                None => "detected",
                Some(true) => "inverted",
                Some(false) => "as named",
            };
            let name = format!("{} {label} ({polarity})", format.definition().name);
            print(&name, &report, window_s);
        }
    }
}
