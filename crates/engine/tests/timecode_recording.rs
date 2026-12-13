//! Opt-in run of a recording of a timecode record through the engine's own
//! path, as the app plays it: every channel of the recording goes into the
//! input feed interleaved (as the audio device delivers it), in blocks of
//! the device's buffer, the renderer decodes the deck's input pair and
//! moves a loaded deck. The recording is only read, never committed:
//!
//!     FADES_TIMECODE_WAV=/path/to/recording.wav FADES_TIMECODE_PAIR=2,3 \
//!         cargo test --release -p fades-engine --test timecode_recording -- --ignored --nocapture
//!
//! Optional: `FADES_TIMECODE_FORMAT` (`traktor_a`, the app's first guess
//! while it detects), `FADES_TIMECODE_RPM45=1`, `FADES_TIMECODE_BLOCK`
//! (frames, default 512), `FADES_TIMECODE_SECONDS` (from the start, default
//! 120), `FADES_TIMECODE_SKIP` (seconds skipped first, default 0),
//! `FADES_TIMECODE_RATE` (the engine's rate; another rate than the file's
//! is reached by linear interpolation).

#[path = "../../timecode/tests/wav/mod.rs"]
mod wav;

use std::io::Read;
use std::sync::Arc;

use fades_engine::timecode::{DeckTimecode, Format, Signal, Table, TimecodeDeck, decoder_config};
use fades_engine::{Command, DeckCommand, Track, channel};

fn env_or<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// The first bytes of the file: enough for `seconds` after `skip`.
fn head(path: &str, skip: f64, seconds: f64) -> Vec<u8> {
    let mut file = std::fs::File::open(path).expect("open the recording");
    let mut probe = vec![0u8; 4096];
    file.read_exact(&mut probe).expect("read the header");
    let one = wav::read_wav(&probe, &[0]);
    let channels = usize::from(u16::from_le_bytes([probe[22], probe[23]]));
    let width = usize::from(u16::from_le_bytes([probe[34], probe[35]]) / 8);
    let bytes = ((skip + seconds) * f64::from(one.rate)) as u64 * (channels * width) as u64 + 4096;
    let mut all = Vec::new();
    std::fs::File::open(path)
        .expect("open the recording")
        .take(bytes)
        .read_to_end(&mut all)
        .expect("read the recording");
    all
}

/// Channel `c` at `rate`, linear interpolation from the file's rate.
fn at_rate(samples: &[f32], from: u32, rate: u32) -> Vec<f32> {
    if from == rate {
        return samples.to_vec();
    }
    let step = f64::from(from) / f64::from(rate);
    let n = (samples.len() as f64 / step) as usize;
    (0..n.saturating_sub(1))
        .map(|i| {
            let x = i as f64 * step;
            let (k, f) = (x as usize, (x.fract()) as f32);
            samples[k] * (1.0 - f) + samples[(k + 1).min(samples.len() - 1)] * f
        })
        .collect()
}

/// The app's record detection on the deck's pair, fed as the app's worker
/// gets it (interleaved stereo, about one screen frame at a time): when it
/// names the record, and which.
fn detect(channels: &[Vec<f32>], (l, r): (usize, usize), rate: u32) {
    use fades_engine::timecode::Detector;
    let tables: Vec<Arc<Table>> = Format::ALL
        .into_iter()
        .map(|f| Arc::new(Table::build(f)))
        .collect();
    let mut detector = Detector::with_tables(&tables, rate, false);
    let frame = rate as usize / 60;
    let mut stereo = Vec::with_capacity(2 * frame);
    for start in (0..channels[l].len()).step_by(frame) {
        let end = (start + frame).min(channels[l].len());
        stereo.clear();
        for i in start..end {
            stereo.extend([channels[l][i], channels[r][i]]);
        }
        if let Some(found) = detector.feed(&stereo) {
            println!(
                "  detected at {:.2} s: {:?}, {} rpm, pitch {:.4}, inverted {}",
                end as f64 / f64::from(rate),
                found.format,
                if found.rpm_45 { 45 } else { 33 },
                found.pitch,
                found.inverted
            );
            return;
        }
    }
    println!("  detected: nothing");
}

/// What the trace watches each block.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Watch {
    mode: fades_engine::timecode::Mode,
    jumps: u64,
    master: Option<usize>,
    synced: bool,
    playing: bool,
    scratching: bool,
}

/// An absolute deck through a whole recording, as the app runs it: the
/// first guess (Traktor A at 33) until detection names the record, then a
/// new decoder with the same settings; every mode change is printed with
/// what the deck, sync and the record did in that block. The deck plays a
/// 120 BPM track of `FADES_TIMECODE_TRACK_S` seconds (default 360); sync
/// with `FADES_TIMECODE_SYNC`: `alone` (default: synced, no other deck),
/// `follow` (another deck plays as the master), `off`. Asserts that the
/// deck stays absolute all through.
#[test]
#[ignore = "needs a recording: FADES_TIMECODE_WAV=/path/to/recording.wav"]
#[allow(clippy::too_many_lines)] // one run, printed as it goes
fn traces_the_absolute_mode_through_a_recording() {
    use fades_engine::timecode::{Detector, Mode};
    use fades_engine::{Grid, SyncCommand};
    let Ok(path) = std::env::var("FADES_TIMECODE_WAV") else {
        eprintln!("FADES_TIMECODE_WAV is not set");
        return;
    };
    let pair = wav::channels_from_env("FADES_TIMECODE_PAIR");
    let block: usize = env_or("FADES_TIMECODE_BLOCK", 512);
    let seconds: f64 = env_or("FADES_TIMECODE_SECONDS", 900.0);
    let track_s: f64 = env_or("FADES_TIMECODE_TRACK_S", 360.0);
    let sync = std::env::var("FADES_TIMECODE_SYNC").unwrap_or_else(|_| "alone".into());

    let bytes = head(&path, 0.0, seconds);
    let count = usize::from(u16::from_le_bytes([bytes[22], bytes[23]]));
    let file = wav::read_wav(&bytes, &pair);
    drop(bytes);
    let rate = file.rate;
    let (left, right) = (&file.channels[0], &file.channels[1]);
    let frames = left.len();

    let (mut renderer, mut controller) = channel(rate);
    let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(block * count * 16);
    renderer.set_input(Some(fades_engine::input::InputFeed::new(
        consumer, count, 4096,
    )));
    let tone = |s: f64| -> Arc<Track> {
        let samples: Vec<f32> = (0..(s * f64::from(rate)) as usize)
            .flat_map(|i| {
                let v = (i as f32 * 0.01).sin() * 0.1;
                [v, v]
            })
            .collect();
        Arc::new(Track::from_stereo(rate, samples))
    };
    let mut setup = vec![
        Command::Deck(0, DeckCommand::Load(tone(track_s))),
        Command::Deck(0, DeckCommand::SetGrid(Some(Grid::new(120.0, 0.0)))),
    ];
    match sync.as_str() {
        "off" => {}
        "follow" => setup.extend([
            Command::Deck(1, DeckCommand::Load(tone(seconds + 60.0))),
            Command::Deck(1, DeckCommand::SetGrid(Some(Grid::new(124.0, 0.0)))),
            Command::Deck(1, DeckCommand::Play),
            Command::Sync(SyncCommand::SetSync(0, true)),
            Command::Sync(SyncCommand::SetSync(1, true)),
        ]),
        _ => setup.extend([
            Command::Sync(SyncCommand::SetSync(0, true)),
            Command::Sync(SyncCommand::SetSync(1, true)),
        ]),
    }
    for command in setup {
        controller.send(command).unwrap();
    }
    let settings = DeckTimecode {
        mode: Mode::Absolute,
        ..DeckTimecode::default()
    };
    let routing = (pair[0] as u16, pair[1] as u16);
    let build = |format: Format, rpm_45: bool| {
        TimecodeDeck::for_engine(
            Arc::new(Table::build(format)),
            decoder_config(format, rate, rpm_45, false),
            routing,
            settings,
        )
    };
    controller
        .send(Command::Timecode(0, Some(build(Format::TraktorA, false))))
        .unwrap();
    let tables: Vec<Arc<Table>> = Format::ALL
        .into_iter()
        .map(|f| Arc::new(Table::build(f)))
        .collect();
    let mut detector = Some(Detector::with_tables(&tables, rate, false));
    println!("{path}: pair {routing:?}, sync {sync}, track {track_s} s, blocks of {block}");

    let mut out = vec![0.0f32; 2 * block];
    let mut interleaved = vec![0.0f32; block * count];
    let mut stereo = Vec::with_capacity(2 * block);
    let mut last: Option<Watch> = None;
    let mut changes = Vec::new();
    let (mut jumps_seen, mut past_safe_at) = (0u64, None);
    for start in (0..frames).step_by(block) {
        let n = block.min(frames - start);
        interleaved.fill(0.0);
        for i in 0..n {
            interleaved[i * count + pair[0]] = left[start + i];
            interleaved[i * count + pair[1]] = right[start + i];
        }
        for &v in &interleaved[..n * count] {
            producer.push(v).expect("the input ring has room");
        }
        renderer.render(&mut out[..2 * n], 2, None);
        controller.collect_garbage();
        let t = (start + n) as f64 / f64::from(rate);
        let state = controller.state();
        let Some(tc) = state.timecode[0] else {
            continue;
        };
        let deck = &state.decks[0];
        let now = Watch {
            mode: tc.mode,
            jumps: deck.jumps,
            master: state.sync.master,
            synced: state.sync.synced[0],
            playing: deck.playing,
            scratching: deck.scratching,
        };
        if tc.past_safe && past_safe_at.is_none() {
            past_safe_at = Some(t);
        }
        // The app's detection: fed until it names the record (a lock of
        // the first guess alone does not stop it).
        if let Some(d) = detector.as_mut() {
            stereo.clear();
            for i in 0..n {
                stereo.extend([left[start + i], right[start + i]]);
            }
            if let Some(found) = d.feed(&stereo) {
                println!(
                    "  {t:7.2} s: detected {:?} {} rpm: new decoder",
                    found.format,
                    if found.rpm_45 { 45 } else { 33 }
                );
                detector = None;
                if (found.format, found.rpm_45) != (Format::TraktorA, false) {
                    controller
                        .send(Command::Timecode(
                            0,
                            Some(build(found.format, found.rpm_45)),
                        ))
                        .unwrap();
                }
            }
        }
        if last.is_none_or(|l| l != now) || deck.jumps != jumps_seen {
            let line = format!(
                "  {t:7.2} s: mode {:?} | jumps {} (+{}) | master {:?} synced {} | playing {} scratching {} | \
                 signal {:?} record {:?} past_safe {} | pos {:.2} / {:.0} tempo {:.4}",
                now.mode,
                now.jumps,
                deck.jumps - jumps_seen,
                now.master,
                now.synced,
                now.playing,
                now.scratching,
                tc.signal,
                tc.record_s.map(|s| (s * 100.0).round() / 100.0),
                tc.past_safe,
                deck.position_s,
                deck.duration_s,
                deck.tempo,
            );
            if last.is_some_and(|l| l.mode != now.mode) {
                changes.push(line.clone());
            }
            // Jumps are many near the end groove: print the first ones.
            if changes.len() < 40 && (jumps_seen < 60 || last.is_some_and(|l| l.mode != now.mode)) {
                println!("{line}");
            }
            jumps_seen = deck.jumps;
            last = Some(now);
        }
    }
    println!("  past_safe first at {past_safe_at:?}; mode changes:");
    for line in &changes {
        println!("{line}");
    }
    // Only the User changes the mode.
    assert!(
        changes.is_empty(),
        "the mode changed on its own: {changes:#?}"
    );
}

/// Every block of a recording through the engine, written as CSV to
/// `FADES_TIMECODE_CSV`: what the decoder read and what the deck did, to
/// see what shocks to the turntable (knocks, a needle jumping) make the
/// deck do. `FADES_TIMECODE_MODE`: `relative` (default) or `absolute`;
/// the record from `FADES_TIMECODE_FORMAT` (default `traktor_a`) and
/// `FADES_TIMECODE_RPM45=1`.
#[test]
#[ignore = "needs a recording: FADES_TIMECODE_WAV=/path/to/recording.wav"]
fn traces_every_block_of_a_recording() {
    use fades_engine::timecode::Mode;
    use std::io::Write;
    let (Ok(path), Ok(csv)) = (
        std::env::var("FADES_TIMECODE_WAV"),
        std::env::var("FADES_TIMECODE_CSV"),
    ) else {
        eprintln!("FADES_TIMECODE_WAV or FADES_TIMECODE_CSV is not set");
        return;
    };
    let pair = wav::channels_from_env("FADES_TIMECODE_PAIR");
    let format = std::env::var("FADES_TIMECODE_FORMAT")
        .ok()
        .and_then(|n| Format::from_name(&n))
        .unwrap_or(Format::TraktorA);
    let rpm_45 = std::env::var("FADES_TIMECODE_RPM45").is_ok_and(|v| v == "1");
    let mode = match std::env::var("FADES_TIMECODE_MODE").as_deref() {
        Ok("absolute") => Mode::Absolute,
        _ => Mode::Relative,
    };
    let block: usize = env_or("FADES_TIMECODE_BLOCK", 512);
    let seconds: f64 = env_or("FADES_TIMECODE_SECONDS", 120.0);

    let bytes = head(&path, 0.0, seconds);
    let count = usize::from(u16::from_le_bytes([bytes[22], bytes[23]]));
    let file = wav::read_wav(&bytes, &pair);
    drop(bytes);
    let rate = file.rate;
    let (left, right) = (&file.channels[0], &file.channels[1]);
    let (mut renderer, mut controller) = channel(rate);
    let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(block * count * 16);
    renderer.set_input(Some(fades_engine::input::InputFeed::new(
        consumer, count, 4096,
    )));
    let track_s = seconds + 60.0;
    let tone: Vec<f32> = (0..(track_s * f64::from(rate)) as usize)
        .flat_map(|i| {
            let v = (i as f32 * 0.01).sin() * 0.1;
            [v, v]
        })
        .collect();
    controller
        .send(Command::Deck(
            0,
            DeckCommand::Load(Arc::new(Track::from_stereo(rate, tone))),
        ))
        .unwrap();
    let settings = DeckTimecode {
        mode,
        ..DeckTimecode::default()
    };
    let routing = (pair[0] as u16, pair[1] as u16);
    let deck = TimecodeDeck::for_engine(
        Arc::new(Table::build(format)),
        decoder_config(format, rate, rpm_45, false),
        routing,
        settings,
    );
    controller.send(Command::Timecode(0, Some(deck))).unwrap();

    let mut out_file = std::io::BufWriter::new(std::fs::File::create(&csv).expect("create csv"));
    writeln!(
        out_file,
        "t,signal,pitch,record_s,position_s,tempo,playing,scratching,rolling,coasting,jumps"
    )
    .unwrap();
    let mut out = vec![0.0f32; 2 * block];
    let mut interleaved = vec![0.0f32; block * count];
    for start in (0..left.len()).step_by(block) {
        let n = block.min(left.len() - start);
        interleaved.fill(0.0);
        for i in 0..n {
            interleaved[i * count + pair[0]] = left[start + i];
            interleaved[i * count + pair[1]] = right[start + i];
        }
        for &v in &interleaved[..n * count] {
            producer.push(v).expect("the input ring has room");
        }
        renderer.render(&mut out[..2 * n], 2, None);
        controller.collect_garbage();
        let state = controller.state();
        let tc = state.timecode[0].expect("the timecode deck runs");
        let deck = &state.decks[0];
        writeln!(
            out_file,
            "{:.5},{:?},{:.5},{},{:.5},{:.5},{},{},{},{},{}",
            (start + n) as f64 / f64::from(rate),
            tc.signal,
            tc.pitch,
            tc.record_s.map_or(String::new(), |s| format!("{s:.4}")),
            deck.position_s,
            deck.tempo,
            u8::from(deck.playing),
            u8::from(deck.scratching),
            u8::from(tc.rolling),
            u8::from(tc.coasting),
            deck.jumps,
        )
        .unwrap();
    }
    println!("{path}: {format:?} {mode:?}, blocks of {block}: written to {csv}");
}

#[test]
#[ignore = "needs a recording: FADES_TIMECODE_WAV=/path/to/recording.wav"]
#[allow(clippy::too_many_lines)] // one run, printed as it goes
fn plays_a_recording_through_the_engine() {
    let Ok(path) = std::env::var("FADES_TIMECODE_WAV") else {
        eprintln!("FADES_TIMECODE_WAV is not set");
        return;
    };
    let pair = wav::channels_from_env("FADES_TIMECODE_PAIR");
    let format = std::env::var("FADES_TIMECODE_FORMAT")
        .ok()
        .and_then(|n| Format::from_name(&n))
        .unwrap_or(Format::TraktorA);
    let rpm_45 = std::env::var("FADES_TIMECODE_RPM45").is_ok_and(|v| v == "1");
    let block: usize = env_or("FADES_TIMECODE_BLOCK", 512);
    let seconds: f64 = env_or("FADES_TIMECODE_SECONDS", 120.0);
    let skip: f64 = env_or("FADES_TIMECODE_SKIP", 0.0);

    let bytes = head(&path, skip, seconds);
    let count = usize::from(u16::from_le_bytes([bytes[22], bytes[23]]));
    let picks: Vec<usize> = (0..count).collect();
    let file = wav::read_wav(&bytes, &picks);
    drop(bytes);
    let rate: u32 = env_or("FADES_TIMECODE_RATE", file.rate);
    let first = (skip * f64::from(file.rate)) as usize;
    let channels: Vec<Vec<f32>> = file
        .channels
        .iter()
        .map(|c| at_rate(&c[first.min(c.len())..], file.rate, rate))
        .collect();
    let frames = channels[0].len();

    let (mut renderer, mut controller) = channel(rate);
    let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(block * count * 16);
    renderer.set_input(Some(fades_engine::input::InputFeed::new(
        consumer, count, 4096,
    )));
    // A loaded deck: a quiet tone as long as the run and a minute more.
    let track_s = seconds + 60.0;
    let tone: Vec<f32> = (0..(track_s * f64::from(rate)) as usize)
        .flat_map(|i| {
            let v = (i as f32 * 0.01).sin() * 0.1;
            [v, v]
        })
        .collect();
    controller
        .send(Command::Deck(
            0,
            DeckCommand::Load(Arc::new(Track::from_stereo(rate, tone))),
        ))
        .unwrap();
    let config = decoder_config(format, rate, rpm_45, false);
    let routing = (pair[0] as u16, pair[1] as u16);
    let deck = TimecodeDeck::for_engine(
        Arc::new(Table::build(format)),
        config,
        routing,
        DeckTimecode::default(),
    );
    controller.send(Command::Timecode(0, Some(deck))).unwrap();
    println!(
        "{path}: {count} channels at {} Hz (engine {rate} Hz), pair {routing:?}, {format:?} {} rpm, \
         blocks of {block}, upsample {:?}, from {skip} s for {:.0} s",
        file.rate,
        if rpm_45 { 45 } else { 33 },
        config.upsample,
        frames as f64 / f64::from(rate),
    );

    let mut out = vec![0.0f32; 2 * block];
    let (mut locked, mut weak, mut none, mut blocks) = (0usize, 0usize, 0usize, 0usize);
    let mut second = (0usize, 0usize, 0usize);
    let per_second = rate as usize / block;
    let mut last_position = 0.0;
    let mut interleaved = vec![0.0f32; block * count];
    for start in (0..frames).step_by(block) {
        let n = block.min(frames - start);
        for i in 0..n {
            for (c, ch) in channels.iter().enumerate() {
                interleaved[i * count + c] = ch[start + i];
            }
        }
        for &v in &interleaved[..n * count] {
            producer.push(v).expect("the input ring has room");
        }
        renderer.render(&mut out[..2 * n], 2, None);
        let state = controller.state();
        let tc = state.timecode[0].expect("the timecode deck runs");
        blocks += 1;
        match tc.signal {
            Signal::Ok => {
                locked += 1;
                second.0 += 1;
            }
            Signal::Weak => {
                weak += 1;
                second.1 += 1;
            }
            Signal::None => {
                none += 1;
                second.2 += 1;
            }
        }
        if blocks.is_multiple_of(per_second * 10) {
            let deck = &state.decks[0];
            println!(
                "  {:6.1} s: locked {:3.0} %, weak {:3.0} %, none {:3.0} % | pitch {:+.4} level {:.3} \
                 quality {:.2} inverted {} record {:?} | deck playing {} pos {:7.2} s (+{:.2}) tempo {:.4}",
                (start + n) as f64 / f64::from(rate),
                100.0 * second.0 as f64 / (per_second * 10) as f64,
                100.0 * second.1 as f64 / (per_second * 10) as f64,
                100.0 * second.2 as f64 / (per_second * 10) as f64,
                tc.pitch,
                tc.level,
                tc.quality,
                tc.inverted,
                tc.record_s.map(|s| (s * 10.0).round() / 10.0),
                deck.playing,
                deck.position_s,
                deck.position_s - last_position,
                deck.tempo,
            );
            last_position = deck.position_s;
            second = (0, 0, 0);
        }
        controller.collect_garbage();
    }
    detect(&channels, (pair[0], pair[1]), rate);
    let share = |n: usize| 100.0 * n as f64 / blocks as f64;
    let state = controller.state();
    println!(
        "  total: locked {:.1} %, weak {:.1} %, none {:.1} % of {blocks} blocks; deck at {:.2} s after {:.2} s of input",
        share(locked),
        share(weak),
        share(none),
        state.decks[0].position_s,
        frames as f64 / f64::from(rate),
    );
}
