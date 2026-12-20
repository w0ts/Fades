//! How much one interface frame costs and sends, with four decks playing:
//! the measure behind keeping the interface fluid. The timing prints its
//! numbers and asserts nothing about time (`--ignored --nocapture`).

use std::time::{Duration, Instant};

use eframe::egui;
use fades_control::{Action, Trigger};

use crate::background_jobs::JobKind;

use super::{Harness, RATE, write_wav};

/// Four decks with a minute of music each, playing.
fn four_playing(name: &str) -> Harness {
    let mut h = Harness::new(name);
    h.app.settings.deck_count = 4;
    let samples: Vec<i16> = (0..RATE as usize * 60)
        .flat_map(|i| {
            let t = i as f32 / RATE as f32;
            let beat = (t * 2.0).fract();
            let kick = (1.0 - beat).powi(8) * (t * 60.0 * std::f32::consts::TAU).sin();
            let hat = ((i * 7919) % 2000) as f32 / 2000.0 - 0.5;
            let s = (kick * 0.8 + hat * 0.1 * (beat * 4.0).fract()) * 20_000.0;
            [s as i16, s as i16]
        })
        .collect();
    let path = write_wav(&h.dir, "music", &samples);
    let id = h.app.browser.add_files(&[path])[0];
    for d in 0..4 {
        h.app.load_from_library(d, id);
    }
    h.until("four decks load", |app| {
        (0..4).all(|d| app.decks[d].track_id() == Some(id))
    });
    h.until_engine("the engine has them", |s| (0..4).all(|d| s.decks[d].loaded));
    let state = h.app.engine_state();
    for d in 0..4 {
        h.app
            .execute(Action::PlayPause { deck: d }, Trigger::Press, &state);
    }
    h.app.flush();
    h.until_engine("they play", |s| (0..4).all(|d| s.decks[d].playing));
    h
}

/// One frame as the window runs it: the app's frame, then the shapes
/// tessellated for the painter. Returns (frame, tessellation).
fn timed_frame(h: &mut Harness) -> (Duration, Duration) {
    let mut out = vec![0.0; 2 * 735];
    h.renderer.render(&mut out, 2, None);
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen)),
        ..egui::RawInput::default()
    };
    let app = &mut h.app;
    let start = Instant::now();
    let egui::FullOutput {
        shapes,
        pixels_per_point,
        mut textures_delta,
        ..
    } = h.ctx.run_ui(input, |ui| app.frame(ui));
    let ran = start.elapsed();
    textures_delta.clear();
    let start = Instant::now();
    let primitives = h.ctx.tessellate(shapes, pixels_per_point);
    let painted = start.elapsed();
    drop(primitives);
    (ran, painted)
}

fn summary(name: &str, mut times: Vec<Duration>) {
    times.sort();
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    let at = |q: f64| times[((times.len() - 1) as f64 * q) as usize];
    println!(
        "{name}: median {:.2} ms, p95 {:.2} ms, max {:.2} ms ({} frames)",
        ms(at(0.5)),
        ms(at(0.95)),
        ms(at(1.0)),
        times.len()
    );
}

#[test]
#[ignore = "a measure: run with --ignored --nocapture"]
fn frame_time_with_four_decks_playing() {
    let mut h = four_playing("fluid-time");
    for _ in 0..60 {
        timed_frame(&mut h);
    }
    let (mut ran, mut painted, mut total) = (Vec::new(), Vec::new(), Vec::new());
    let mut phases: Vec<(&str, Duration)> = Vec::new();
    for _ in 0..300 {
        let (r, p) = timed_frame(&mut h);
        ran.push(r);
        painted.push(p);
        total.push(r + p);
        for (label, spent) in h.app.watchdog.frame.spent() {
            match phases.iter_mut().find(|(l, _)| *l == label) {
                Some(entry) => entry.1 += spent,
                None => phases.push((label, spent)),
            }
        }
    }
    for (label, spent) in phases {
        println!(
            "  {label}: {:.2} ms a frame",
            spent.as_secs_f64() * 1000.0 / 300.0
        );
    }
    summary("app frame", ran);
    summary("tessellation", painted);
    summary("frame + tessellation", total);
}

#[test]
#[ignore = "a measure: run with --ignored --nocapture"]
fn frame_time_while_a_track_loads() {
    let mut h = four_playing("fluid-load");
    let path = write_wav(&h.dir, "other", &vec![1000i16; 2 * RATE as usize * 240]);
    let other = h.app.browser.add_files(&[path])[0];
    for _ in 0..60 {
        timed_frame(&mut h);
    }
    let mut worst = Vec::new();
    for round in 0..4 {
        // A playing deck takes no load: this one stops first, the others
        // play on.
        let state = h.app.engine_state();
        h.app.execute(
            Action::PlayPause { deck: round % 4 },
            Trigger::Press,
            &state,
        );
        h.app.flush();
        h.until_engine("it stops", |s| !s.decks[round % 4].playing);
        let start = Instant::now();
        h.app.load_from_library(round % 4, other);
        let asked = start.elapsed();
        let mut frames = Vec::new();
        while h.app.decks[round % 4].track_id() != Some(other) {
            let (r, p) = timed_frame(&mut h);
            frames.push(r + p);
            assert!(frames.len() < 5000, "the load ends");
        }
        for _ in 0..30 {
            let (r, p) = timed_frame(&mut h);
            frames.push(r + p);
        }
        let max = frames.iter().max().copied().unwrap_or_default();
        println!(
            "load {round}: asking took {:.2} ms; {} frames until loaded and 30 after, worst {:.2} ms",
            asked.as_secs_f64() * 1000.0,
            frames.len(),
            max.as_secs_f64() * 1000.0
        );
        worst.extend(frames);
    }
    summary("frames around loads", worst);
}

/// Commands a frame sends with nothing changing: none should go out
/// (while the audio stops, they would fill the engine's queue).
#[test]
fn an_idle_frame_sends_no_commands() {
    let mut h = four_playing("fluid-idle");
    // The analysis of the track loaded still runs: its grid would be sent
    // when it lands. Idle is once it has.
    h.until("the decks are analysed", |app| {
        (0..4).all(|d| !app.decks[d].is_analysing())
    });
    // The track's beat grid and sections, found behind, would reach all four
    // decks: what waits is stopped, and the one being worked on lands first.
    let behind = [JobKind::BeatGrids, JobKind::Sections];
    for kind in behind {
        h.app.browser.stop_job(kind);
    }
    h.until("the background work landed", |app| {
        let jobs = app.browser.background_jobs();
        !jobs.iter().any(|j| behind.contains(&j.kind))
    });
    for _ in 0..30 {
        h.frame();
    }
    let sender = h
        .app
        .engine
        .as_mut()
        .expect("engine")
        .controller()
        .command_sender();
    let free = sender.free_slots();
    let screen = h.screen;
    let input = || egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
        ..egui::RawInput::default()
    };
    // No audio callback meanwhile: whatever the frames send stays queued.
    for _ in 0..10 {
        let app = &mut h.app;
        let mut out = h.ctx.run_ui(input(), |ui| app.frame(ui));
        out.textures_delta.clear();
    }
    let sent = free - sender.free_slots();
    println!("10 idle frames sent {sent} commands");
    assert_eq!(sent, 0, "idle frames send nothing");
}
